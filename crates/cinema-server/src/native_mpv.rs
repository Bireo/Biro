//! Real Native GPU-Next Cinema Engine Controller (`native_mpv.rs`):
//! Launches the downloaded `mpv.exe` (`--vo=gpu-next` / `libplacebo` / Vulkan / D3D11VPP RTX VSR)
//! with tiered L1–L4 super-resolution (CAS / Anime4K S-M-L / ArtCNN C4F16-F32 / RTX VSR /
//! L4 SPAN x2 & 2x-AnimeJaNai ONNX DirectML) and real VapourSynth + VS-ORT DirectML `RIFE v4.25 Lite`
//! 60fps script, with strict VRAM mutual exclusion and preservation of original video when the requested model is unavailable.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static SESSION_SEQUENCE: AtomicU64 = AtomicU64::new(1);

const PIPE_PATH: &str = r"\\.\pipe\biro-mpv-ipc";
#[path = "native_mpv_ipc.rs"]
mod ipc;

pub(crate) fn subscribe_live_events() -> tokio::sync::broadcast::Receiver<u64> {
    ipc::subscribe_live_events()
}
#[path = "native_vs_evidence.rs"]
mod vs_output;
/// Real-time zero-copy `alpha_deblend_purify.glsl` uniform payload (`glsl-shader-opts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlphaPurifyParams {
    #[serde(default)]
    pub enabled: bool,
    /// Normalized active-video ROI `[x0, y0, x1, y1]` in `[0, 1]`.
    #[serde(default)]
    pub roi: [f32; 4],
    /// Estimated mean watermark alpha in `[0.0, 0.78]`.
    #[serde(default)]
    pub alpha: f32,
    /// Estimated watermark color RGB `[r, g, b]` in `[0.0, 1.0]`.
    #[serde(default = "default_wm_rgb")]
    pub w_rgb: [f32; 3],
    /// ROI edge feathering in pixels `[0.0, 16.0]`.
    #[serde(default = "default_wm_feather")]
    pub feather: f32,
    /// Protect bottom subtitle zone (`uv.y >= 0.76`).
    #[serde(default = "default_true")]
    pub protect_bottom_subs: bool,
}

impl Default for AlphaPurifyParams {
    fn default() -> Self {
        Self {
            enabled: false,
            roi: [0.0; 4],
            alpha: 0.0,
            w_rgb: default_wm_rgb(),
            feather: default_wm_feather(),
            protect_bottom_subs: true,
        }
    }
}

fn default_wm_rgb() -> [f32; 3] {
    [1.0, 1.0, 1.0]
}

fn default_wm_feather() -> f32 {
    2.0
}

fn default_true() -> bool {
    true
}

/// mpv `osd-dimensions` geometry snapshot (physical pixels inside embedded HWND / window).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OsdDimensions {
    pub w: f64,
    pub h: f64,
    pub ml: f64,
    pub mr: f64,
    pub mt: f64,
    pub mb: f64,
}

/// Maps a frontend window selection rectangle `(win_x, win_y, win_w, win_h)`—accepting either
/// normalized `[0, 1]` viewport coordinates or physical pixel coordinates—bijectively into
/// active video UV `[x0, y0, x1, y1]` after stripping letterbox/pillarbox black bars.
/// Returns `None` if dimensions are invalid or the selection has no overlap with the video area.
#[allow(dead_code)]
pub fn map_window_rect_to_video_uv(
    dims: &OsdDimensions,
    win_x: f64,
    win_y: f64,
    win_w: f64,
    win_h: f64,
) -> Option<[f64; 4]> {
    if ![
        dims.w, dims.h, dims.ml, dims.mr, dims.mt, dims.mb, win_x, win_y, win_w, win_h,
    ]
    .iter()
    .all(|v| v.is_finite())
    {
        return None;
    }
    if dims.w <= 0.0
        || dims.h <= 0.0
        || dims.ml < 0.0
        || dims.mr < 0.0
        || dims.mt < 0.0
        || dims.mb < 0.0
        || win_w <= 0.0
        || win_h <= 0.0
    {
        return None;
    }
    let active_w = dims.w - dims.ml - dims.mr;
    let active_h = dims.h - dims.mt - dims.mb;
    if active_w <= 1.0 || active_h <= 1.0 {
        return None;
    }

    let is_normalized = win_x >= 0.0
        && win_y >= 0.0
        && win_w <= 1.0
        && win_h <= 1.0
        && (win_x + win_w) <= 1.0001
        && (win_y + win_h) <= 1.0001;

    let (px0, py0, px1, py1) = if is_normalized {
        (
            win_x * dims.w,
            win_y * dims.h,
            (win_x + win_w) * dims.w,
            (win_y + win_h) * dims.h,
        )
    } else {
        (win_x, win_y, win_x + win_w, win_y + win_h)
    };

    let u0 = ((px0 - dims.ml) / active_w).clamp(0.0, 1.0);
    let v0 = ((py0 - dims.mt) / active_h).clamp(0.0, 1.0);
    let u1 = ((px1 - dims.ml) / active_w).clamp(0.0, 1.0);
    let v1 = ((py1 - dims.mt) / active_h).clamp(0.0, 1.0);

    if u1 <= u0 + 1e-6 || v1 <= v0 + 1e-6 {
        return None;
    }
    Some([u0, v0, u1, v1])
}

fn parse_osd_dimensions(val: &Value) -> Option<OsdDimensions> {
    let obj = val.as_object()?;
    let w = obj.get("w")?.as_f64()?;
    let h = obj.get("h")?.as_f64()?;
    let ml = obj.get("ml").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let mr = obj.get("mr").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let mt = obj.get("mt").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let mb = obj.get("mb").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if w > 0.0
        && h > 0.0
        && [w, h, ml, mr, mt, mb].iter().all(|v| v.is_finite())
        && ml >= 0.0
        && mr >= 0.0
        && mt >= 0.0
        && mb >= 0.0
    {
        Some(OsdDimensions {
            w,
            h,
            ml,
            mr,
            mt,
            mb,
        })
    } else {
        None
    }
}

/// Maps any current or legacy super-resolution key into the 4 curated v2.2 preset tiers:
/// `"light" | "cinema" | "anime" | "flagship" | "off"`.
#[allow(dead_code)]
pub fn canonical_sr_tier_group(mode: &str) -> &'static str {
    match mode {
        "light" | "fsr_easu" | "cas_light" => "light",
        "cinema" | "rtx_vsr" | "art_cnn_c4_f32" | "art_cnn_c4_f16" | "dlss_detail" | "ultra_4k" => {
            "cinema"
        }
        "anime" | "anime4k_large" | "anime4k_medium" | "anime4k_small" => "anime",
        "artcnn_dml_c4f16" | "artcnn_dml_c4f32" | "flagship" | "span_onnx" | "animejanai_onnx" | "anime_janai_onnx" | "real_esrgan_onnx" => {
            "flagship"
        }
        _ => "off",
    }
}

/// Resolves a true 3D `.cube` LUT file from `<shaders_dir>/../luts/<lut>.cube`,
/// `./assets/luts/<lut>.cube`, or `<exe_dir>/assets/luts/<lut>.cube`.
pub fn resolve_lut_cube_path(shaders_dir: &Path, lut: &str) -> Option<PathBuf> {
    let key = lut.trim();
    if key.is_empty()
        || key.eq_ignore_ascii_case("none")
        || key.eq_ignore_ascii_case("off")
        || key.contains("..")
        || key.contains('/')
        || key.contains('\\')
    {
        return None;
    }
    let filename = if key.to_ascii_lowercase().ends_with(".cube") {
        key.to_string()
    } else {
        format!("{key}.cube")
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(parent) = shaders_dir.parent() {
        dirs.push(parent.join("luts"));
    }
    dirs.push(PathBuf::from("assets").join("luts"));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.join("assets").join("luts"));
        }
    }
    for dir in dirs {
        let cand = dir.join(&filename);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// Aggregates all live `//!PARAM` uniforms (`split_pos`, `letterbox_top/bottom`,
/// `wm_enabled`, `wm_x0..wm_y1`, `wm_alpha`, `wm_wr..wm_wb`, `wm_feather`, `protect_bottom_subs`)
/// into a single comma-separated mpv `glsl-shader-opts` string for zero-restart IPC hot-update.
pub fn build_glsl_shader_opts(
    split_compare: Option<f64>,
    letterbox_top: Option<f32>,
    letterbox_bottom: Option<f32>,
    alpha_purify: Option<&AlphaPurifyParams>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(sp) = split_compare.filter(|v| v.is_finite()) {
        parts.push(format!("split_pos={:.3}", sp.clamp(0.05, 0.95)));
    }
    if let Some(top) = letterbox_top.filter(|v| v.is_finite()) {
        parts.push(format!("letterbox_top={:.4}", top.clamp(0.0, 0.22)));
    }
    if let Some(bot) = letterbox_bottom.filter(|v| v.is_finite()) {
        parts.push(format!("letterbox_bottom={:.4}", bot.clamp(0.0, 0.22)));
    }
    if let Some(ap) = alpha_purify {
        let x0 = if ap.roi[0].is_finite() {
            ap.roi[0].clamp(0.0, 1.0)
        } else {
            0.0
        };
        let y0 = if ap.roi[1].is_finite() {
            ap.roi[1].clamp(0.0, 1.0)
        } else {
            0.0
        };
        let x1 = if ap.roi[2].is_finite() {
            ap.roi[2].clamp(x0, 1.0)
        } else {
            x0
        };
        let y1 = if ap.roi[3].is_finite() {
            ap.roi[3].clamp(y0, 1.0)
        } else {
            y0
        };
        let alpha = if ap.alpha.is_finite() {
            ap.alpha.clamp(0.0, 0.78)
        } else {
            0.0
        };
        let wr = if ap.w_rgb[0].is_finite() {
            ap.w_rgb[0].clamp(0.0, 1.0)
        } else {
            1.0
        };
        let wg = if ap.w_rgb[1].is_finite() {
            ap.w_rgb[1].clamp(0.0, 1.0)
        } else {
            1.0
        };
        let wb = if ap.w_rgb[2].is_finite() {
            ap.w_rgb[2].clamp(0.0, 1.0)
        } else {
            1.0
        };
        let feather = if ap.feather.is_finite() {
            ap.feather.clamp(0.0, 16.0)
        } else {
            2.0
        };
        parts.push(format!("wm_enabled={:.1}", if ap.enabled { 1.0 } else { 0.0 }));
        parts.push(format!("wm_x0={x0:.5}"));
        parts.push(format!("wm_y0={y0:.5}"));
        parts.push(format!("wm_x1={x1:.5}"));
        parts.push(format!("wm_y1={y1:.5}"));
        parts.push(format!("wm_alpha={alpha:.4}"));
        parts.push(format!("wm_wr={wr:.4}"));
        parts.push(format!("wm_wg={wg:.4}"));
        parts.push(format!("wm_wb={wb:.4}"));
        parts.push(format!("wm_feather={feather:.2}"));
        parts.push(format!(
            "protect_bottom_subs={:.1}",
            if ap.protect_bottom_subs { 1.0 } else { 0.0 }
        ));
    }
    parts.join(",")
}

/// Formats zero-restart multi-box watermark / OCR erasure uniforms for `purify_erase.glsl`.
pub fn build_erase_shader_opts(erase_enabled: bool, boxes: &[[f32; 4]]) -> String {
    let valid_boxes: Vec<[f32; 4]> = boxes
        .iter()
        .copied()
        .filter(|b| {
            b.iter().all(|v| v.is_finite())
                && b[2].clamp(0.0, 1.0) > b[0].clamp(0.0, 1.0) + 0.002
                && b[3].clamp(0.0, 1.0) > b[1].clamp(0.0, 1.0) + 0.002
        })
        .take(4)
        .collect();
    let active = erase_enabled && !valid_boxes.is_empty();
    let mut parts: Vec<String> = Vec::with_capacity(17);
    parts.push(format!("erase_enabled={:.1}", if active { 1.0 } else { 0.0 }));
    for i in 0..4 {
        let [x0, y0, x1, y1] = valid_boxes.get(i).copied().unwrap_or([0.0; 4]);
        let cx0 = x0.clamp(0.0, 1.0);
        let cy0 = y0.clamp(0.0, 1.0);
        let cx1 = x1.clamp(cx0, 1.0);
        let cy1 = y1.clamp(cy0, 1.0);
        parts.push(format!("e{i}_x0={cx0:.5}"));
        parts.push(format!("e{i}_y0={cy0:.5}"));
        parts.push(format!("e{i}_x1={cx1:.5}"));
        parts.push(format!("e{i}_y1={cy1:.5}"));
    }
    parts.join(",")
}

static GLOBAL_NATIVE_MPV: OnceLock<Mutex<Option<NativeMpvController>>> = OnceLock::new();
static NATIVE_VIDEO_HOSTS: OnceLock<Mutex<std::collections::HashMap<i64, bool>>> = OnceLock::new();

fn native_video_hosts() -> &'static Mutex<std::collections::HashMap<i64, bool>> {
    NATIVE_VIDEO_HOSTS.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

#[cfg(windows)]
fn is_own_native_video_hwnd(wid: i64) -> bool {
    if wid <= 0 || wid > i64::from(u32::MAX) { return false; }
    // Raw Win32 identity checks avoid relying on the caller's HWND string/JS state.
    #[link(name = "user32")]
    unsafe extern "system" {
        fn IsWindow(hwnd: *mut std::ffi::c_void) -> i32;
        fn GetWindowThreadProcessId(hwnd: *mut std::ffi::c_void, pid: *mut u32) -> u32;
        fn GetClassNameW(hwnd: *mut std::ffi::c_void, name: *mut u16, count: i32) -> i32;
    }
    let hwnd = wid as usize as *mut std::ffi::c_void;
    let mut pid = 0u32;
    let mut class = [0u16; 128];
    unsafe {
        if IsWindow(hwnd) == 0 || GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || pid != std::process::id() { return false; }
        let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        len > 0 && String::from_utf16_lossy(&class[..len as usize]) == "BiroNativeVideoHostWnd"
    }
}
#[cfg(not(windows))]
fn is_own_native_video_hwnd(_wid: i64) -> bool { false }

pub fn register_video_host(wid: i64) -> bool {
    if !is_own_native_video_hwnd(wid) { return false; }
    native_video_hosts().lock().is_ok_and(|mut g| { g.insert(wid, false); true })
}
pub fn activate_video_host(wid: i64) -> bool {
    if !is_own_native_video_hwnd(wid) { return false; }
    let old=if let Ok(mut g)=native_video_hosts().lock() {
        if !g.contains_key(&wid) {return false}
        let old=g.iter().filter_map(|(&id,&active)| (active&&id!=wid).then_some(id)).collect::<Vec<_>>();
        for active in g.values_mut(){*active=false;}
        g.insert(wid,true);old
    }else{return false};
    for id in old { stop_global_for_host(id); }
    true
}
fn video_host_active(wid: i64) -> bool {
    is_own_native_video_hwnd(wid) && native_video_hosts().lock().is_ok_and(|g| g.get(&wid) == Some(&true))
}
fn stop_global_for_host(wid: i64) {
    let ctrl = GLOBAL_NATIVE_MPV.get().and_then(|s| s.lock().ok()).and_then(|g| g.clone());
    if let Some(ctrl) = ctrl { ctrl.stop_for_host(wid); }
}
pub fn deactivate_video_host(wid: i64) {
    if let Ok(mut g) = native_video_hosts().lock() { if let Some(active) = g.get_mut(&wid) { *active = false; } }
    stop_global_for_host(wid);
}
pub fn unregister_video_host(wid: i64) {
    if let Ok(mut g) = native_video_hosts().lock() { g.remove(&wid); }
    stop_global_for_host(wid);
}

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

/// Aspect semantics match HTML object-fit. A request is not proof of a rendered native frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AspectMode {
    #[default]
    Contain,
    Cover,
    Fill,
}
impl AspectMode {
    fn keepaspect(self) -> bool { self != Self::Fill }
    fn panscan(self) -> f64 { if self == Self::Cover { 1.0 } else { 0.0 } }
    fn launch_args(self) -> [String; 5] {
        [format!("--keepaspect={}", if self.keepaspect() { "yes" } else { "no" }),
         format!("--panscan={:.1}", self.panscan()), "--keepaspect-window=no".into(),
         "--video-unscaled=no".into(), "--video-zoom=0".into()]
    }
    fn commands(self) -> [Value; 2] {
        [json!(["set_property", "options/keepaspect", self.keepaspect()]),
         json!(["set_property", "options/panscan", self.panscan()])]
    }
}
fn native_flag(value: Option<&Value>) -> Option<bool> {
    value.and_then(|v| v.as_bool().or_else(|| match v.as_str()? { "yes" => Some(true), "no" => Some(false), _ => None }))
}
const ASPECT_PROPERTIES: &[&str] = &["options/keepaspect", "options/panscan", "fullscreen", "vo-configured"];
fn observed_aspect_mode(props: &std::collections::HashMap<String, Value>) -> Option<AspectMode> {
    // Do not claim an active fit from argument construction or an absent VO.
    // mpv documents keepaspect=no as ignored in its own fullscreen mode. Biro's
    // embedded Win32 host may fullscreen without setting that mpv property.
    if native_flag(props.get("vo-configured")) != Some(true) { return None; }
    let keep = native_flag(props.get("options/keepaspect"))?;
    let pan = props.get("options/panscan")?.as_f64()?;
    if !pan.is_finite() { return None; }
    if !keep {
        return if native_flag(props.get("fullscreen")) == Some(false) && pan.abs() < 0.001 { Some(AspectMode::Fill) } else { None };
    }
    if pan.abs() < 0.001 { Some(AspectMode::Contain) }
    else if (pan - 1.0).abs() < 0.001 { Some(AspectMode::Cover) }
    else { None } // externally configured intermediate zoom; not one of these UI modes
}

/// Optional decoded source geometry hint from the active HTML media generation;
/// never trusted to bypass the VapourSynth script's own real source budget.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct NativeSourceSizeHint { pub width:u32, pub height:u32 }

#[derive(Debug, Clone, Deserialize)]
pub struct NativeLaunchReq {
    #[serde(default)] pub art_manual_animation:bool,
    #[serde(default)] pub art_relaunch:Option<ArtRelaunchReq>,
    pub stream_url: String,
    #[serde(default)]
    pub source_size_hint: Option<NativeSourceSizeHint>,
    #[serde(default)]
    pub span_manual_animation: bool, // source-scoped explicit choice, never auto-classify a movie
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub start_sec: f64,
    #[serde(default)]
    pub aspect_mode: AspectMode,
    /// `"off" | "cas_light" | "anime4k_small" | "anime4k_medium" | "anime4k_large" | "art_cnn_c4_f16" | "art_cnn_c4_f32" | "rtx_vsr" | "span_onnx" | "animejanai_onnx"`
    #[serde(default = "default_sr")]
    pub super_res: String,
    #[serde(default = "default_sr_strength")]
    pub sr_strength: f64,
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
    /// Optional top letterbox purification fraction `[0.0..0.22]` (`letterbox_purify.glsl`).
    #[serde(default)]
    pub letterbox_top: Option<f32>,
    /// Optional bottom letterbox purification fraction `[0.0..0.22]` (`letterbox_purify.glsl`).
    #[serde(default)]
    pub letterbox_bottom: Option<f32>,
    /// Optional zero-copy physical inverse alpha deblend watermark shader params.
    #[serde(default)]
    pub alpha_purify: Option<AlphaPurifyParams>,
    /// Keep `purify_erase.glsl` armed for zero-restart OCR / manual ROI watermark erasure.
    #[serde(default)]
    pub erase_enabled: bool,
    /// Up to 4 normalized `[x0, y0, x1, y1]` boxes for `purify_erase.glsl`.
    #[serde(default)]
    pub erase_boxes: Vec<[f32; 4]>,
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
    #[serde(default)] pub art_manual_animation:bool,
    #[serde(default)] pub art_load_id:Option<u64>,
    #[serde(default)]
    pub span_manual_animation: bool,
    #[serde(default)]
    pub aspect_mode: Option<AspectMode>,
    /// Optional identity from the launch response; prevents a queued fit update hitting another title.
    #[serde(default)]
    pub expected_session_id: Option<String>,
    /// SDR gpu-next video-signal equalizer offset, not monitor brightness or RGB gain.
    #[serde(default)]
    pub native_brightness_offset: Option<i32>,
    #[serde(default)]
    pub super_res: Option<String>,
    #[serde(default)]
    pub sr_strength: Option<f64>,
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
    pub letterbox_top: Option<f32>,
    #[serde(default)]
    pub letterbox_bottom: Option<f32>,
    #[serde(default)]
    pub alpha_purify: Option<AlphaPurifyParams>,
    #[serde(default)]
    pub erase_enabled: Option<bool>,
    #[serde(default)]
    pub erase_boxes: Option<Vec<[f32; 4]>>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable_f64")]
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

fn deserialize_optional_nullable_f64<'de, D>(de: D) -> Result<Option<Option<f64>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<f64>::deserialize(de)?))
}

#[cfg(test)]
#[test]
fn hot_update_split_compare_distinguishes_absent_null_and_value() {
    let absent: NativeHotUpdateReq = serde_json::from_str(r#"{}"#).unwrap();
    assert_eq!(absent.split_compare, None);
    let explicit_off: NativeHotUpdateReq = serde_json::from_str(r#"{"split_compare":null}"#).unwrap();
    assert_eq!(explicit_off.split_compare, Some(None));
    let explicit_on: NativeHotUpdateReq = serde_json::from_str(r#"{"split_compare":0.42}"#).unwrap();
    assert_eq!(explicit_on.split_compare, Some(Some(0.42)));
}

fn default_sr_strength() -> f64 { 1.0 }

fn default_sr() -> String {
    "off".to_string()
}

fn default_hwdec_mode() -> String {
    "auto".to_string()
}

/// Maps Biro color LUT preset names to `(contrast, saturation, gamma, brightness)` mpv eq values.
pub fn audio_dsp_af_filter(mode: &str) -> Option<&'static str> {
    match mode {
        "spatial_hrtf" => Some(
            "lavfi=[stereowiden=delay=18:feedback=0.32:crossfeed=0.25:drymix=0.82,aecho=0.85:0.75:24|42:0.28|0.18,bass=g=6.5:f=90:w=0.7,treble=g=2.5:f=7000:w=0.6,alimiter=limit=0.95]",
        ),
        "night_dialogue_boost" => Some(
            "lavfi=[highpass=f=145,bass=g=-4.5:f=110:w=0.8,equalizer=f=2200:t=q:w=1.1:g=8.5,equalizer=f=3600:t=q:w=1.3:g=5.0,acompressor=threshold=-24dB:ratio=6:attack=6:release=160:makeup=3.5,alimiter=limit=0.95]",
        ),
        "spatial_night_combo" => Some(
            "lavfi=[highpass=f=90,stereowiden=delay=14:feedback=0.24:crossfeed=0.25:drymix=0.86,equalizer=f=2300:t=q:w=1.1:g=6.5,acompressor=threshold=-23dB:ratio=5:attack=8:release=170:makeup=2.5,alimiter=limit=0.95]",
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
    /// Current Biro data root; generated GPU cache is isolated here, not in the sealed pack.
    pub cache_root: Option<&'a Path>,
    pub vapoursynth_dir: Option<&'a Path>,
    pub rife_vpy: Option<&'a Path>,
    pub rife_heavy_vpy: Option<&'a Path>,
    pub l4_span_vpy: Option<&'a Path>,
    pub l4_realesrgan_vpy: Option<&'a Path>,
    pub artcnn_dml_vpy:Option<&'a Path>,
    pub l4_animejanai_vpy: Option<&'a Path>,
    pub tensorrt_ready: bool,
    pub tensorrt_plugins_dir: Option<&'a Path>,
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
    pub effective_rtx_hdr: bool,
    pub embedded: bool,
    pub active_shaders: Vec<String>,
    pub shader_paths: Vec<PathBuf>,
    pub shader_opts: String,
    pub lut_cube_path: Option<PathBuf>,
    pub vf_entries: Vec<String>,
    pub backend: String,
    pub warnings: Vec<String>,
    pub args: Vec<String>,
    pub vs_env_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NativePlayerSessionInfo {
    pub session_id: String,
    pub requested_aspect_mode: AspectMode,
    pub effective_aspect_mode: Option<AspectMode>,
    pub running: bool,
    pub embedded: bool,
    pub wid: Option<i64>,
    pub title: String,
    pub tier: String,
    pub super_res: String,
    pub effective_super_res: String,
    pub requested_sr_strength: f64,
    pub effective_sr_strength: Option<f64>,
    pub observed_super_res: Option<String>,
    pub observed_interp: Option<String>,
    pub observed_generated_fps: Option<u32>, // media PTS only, never real-time presentation
    pub interp: String,
    pub effective_interp: String,
    pub hwdec_mode: String,
    pub effective_hwdec: String,
    pub gpu_api: String,
    pub uses_vapoursynth: bool,
    pub rtx_hdr: bool,
    // Resolved request, not evidence that an NVIDIA driver actually applied it.
    pub effective_rtx_hdr: bool,
    pub runtime_confirmed: bool,
    pub requested_native_brightness_offset: i32,
    pub effective_native_brightness_offset: Option<i32>,
    pub native_brightness_supported: bool,
    pub gpu_identity: Option<Value>,
    pub deband: bool,
    pub lut: String,
    pub audio_dsp: String,
    pub active_shaders: Vec<String>,
    pub backend: String,
    pub vs_backend: String,
    pub warnings: Vec<String>,
}

/// Pure launch-plan resolver for tiered L1–L4 super-resolution, VRAM guards, L4+RIFE mutual
/// exclusion (<10240 MB VRAM), and graceful preservation of original video when an L4 path is unavailable.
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

    // 4-tier curated super-resolution mapping (v2.2) with 100% backward compatibility for legacy keys:
    // 1) Light General:  light / fsr_easu / cas_light
    // 2) Live Cinema:    cinema / rtx_vsr / art_cnn_c4_f32 (+ legacy art_cnn_c4_f16 / dlss_detail / ultra_4k)
    // 3) Anime Pro:      anime / anime4k_large (+ legacy anime4k_small / anime4k_medium)
    // 4) Flagship AI:    flagship / span_onnx / animejanai_onnx (+ legacy real_esrgan_onnx / anime_janai_onnx)
    let (mut tier, mut effective_super_res) = match req.super_res.as_str() {
        "off" | "" => ("off".to_string(), "off".to_string()),
        "light" | "fsr_easu" => ("FSR".to_string(), "fsr_easu".to_string()),
        "cas_light" => ("FSR".to_string(), "cas_light".to_string()),
        "anime4k_small" => ("L2".to_string(), "anime4k_small".to_string()),
        "anime4k_medium" => ("L3".to_string(), "anime4k_medium".to_string()),
        "anime" | "anime4k_large" => ("L3".to_string(), "anime4k_large".to_string()),
        "art_cnn_c4_f16" | "dlss_detail" => ("L3".to_string(), "art_cnn_c4_f16".to_string()),
        "cinema" | "art_cnn_c4_f32" | "ultra_4k" => {
            ("L3".to_string(), "art_cnn_c4_f32".to_string())
        }
        key @ ("artcnn_dml_c4f16"|"artcnn_dml_c4f32")=>{
            let expected=format!("{key}.vpy");
            if !cfg!(windows)|| !env.is_discrete_gpu || env.vram_mb<5600 || req.rtx_hdr ||
                !env.artcnn_dml_vpy.is_some_and(|v|v.file_name().and_then(|x|x.to_str())==Some(expected.as_str())){
                return Err("ArtCNN DirectML 需要 ≥6GB 独立显卡与已核验的 AI 超分拓展包（SDR 模式）".into());
            }
            active_l4_vpy=env.artcnn_dml_vpy;
            ("L4".into(),key.to_owned())
        }
        "rtx_vsr" => ("L3".to_string(), "rtx_vsr".to_string()),
        "flagship" | "span_onnx" | "real_esrgan_onnx" | "apisr_onnx" | "animejanai_onnx" | "anime_janai_onnx" => {
            let is_span = matches!(req.super_res.as_str(), "flagship" | "span_onnx");
            let is_esrgan = matches!(req.super_res.as_str(), "real_esrgan_onnx" | "apisr_onnx");
            // DXGI reports ~5994 MB on real 6GB discrete GPUs (RTX 3060 Laptop, etc.)
            if !(env.is_discrete_gpu && env.vram_mb >= 5600) {
                warnings.push(
                    "AI 模型需要已验证的 >=6GB 独立显卡路径，保留原画。"
                        .into(),
                );
                ("off".to_string(), "off".to_string())
            } else if let Some(vpy) = if is_esrgan {
                env.l4_realesrgan_vpy
            } else if is_span {
                env.l4_span_vpy
            } else {
                env.l4_animejanai_vpy
            } {
                active_l4_vpy = Some(vpy);
                let eff_key = if is_esrgan {
                    "real_esrgan_onnx"
                } else if is_span {
                    "span_onnx"
                } else {
                    "animejanai_onnx"
                };
                ("L4".to_string(), eff_key.to_string())
            } else {
                warnings.push(
                    format!("{} 模型或运行时未验证，保留原画，不替换其他模型。", req.super_res),
                );
                ("off".to_string(), "off".to_string())
            }
        }
        _ => ("off".to_string(), "off".to_string()),
    };

    // RTX VSR needs a matching D3D11 hardware surface. Never substitute
    // an unrelated, unproved neural shader for the explicitly requested mode.
    if effective_super_res == "rtx_vsr" && (hwdec_req == "sw" || !env.is_discrete_gpu) {
        warnings.push("RTX VSR 当前解码或设备路径未确认；关闭超分并保留原画，不替换其他模型".into());
        tier = "off".into();
        effective_super_res = "off".into();
    }

    // Resolve frame interpolation + L4/RIFE VRAM mutual exclusion (<10240 MB)
    let wants_heavy=req.interp=="rife_v4_26_heavy";
    let wants_lite=matches!(req.interp.as_str(),"rife_v4_25_lite"|"rife_60fps");
    let wants_rife=wants_heavy||wants_lite||matches!(req.interp.as_str(),"rife_lite_half_scale"|"rife_lite_full"|"rife_high_full");
    let mut active_rife_vpy:Option<&Path>=None;
    let effective_interp=if wants_rife {
        if tier=="L4"&&env.vram_mb<10_240{
            warnings.push("显存预算不足；ONNX 超分与 RIFE 互斥，已切换为影院平滑".into());
            "display_resample".to_string()
        }else if wants_heavy{
            if env.is_discrete_gpu&&env.vram_mb>=5600&&env.rife_heavy_vpy.is_some(){
                active_rife_vpy=env.rife_heavy_vpy;
                "rife_v4_26_heavy".to_string()
            }else{
                warnings.push("RIFE 4.26 Heavy 需要 ≥6GB 独显与 AI 超分补帧包，当前仅显示平滑".into());
                "display_resample".to_string()
            }
        }else if wants_lite&&env.is_discrete_gpu&&env.vram_mb>=5600&&env.rife_vpy.is_some(){
            active_rife_vpy=env.rife_vpy;
            "rife_v4_25_lite".to_string()
        }else{
            warnings.push("RIFE 60 帧补帧需要 ≥6GB 独显与已核验的 AI 超分补帧包，当前仅显示平滑".into());
            "display_resample".to_string()
        }
    }else if matches!(req.interp.as_str(),"display_resample"|"temporal_smooth"){
        "display_resample".to_string()
    }else{
        "off".to_string()
    };

    let uses_vapoursynth = active_l4_vpy.is_some() || active_rife_vpy.is_some();
    if uses_vapoursynth && effective_super_res == "rtx_vsr" {
        warnings.push("VapourSynth 路径与 RTX VSR 不兼容；关闭超分并保留原画，不替换其他模型".into());
        tier = "off".into();
        effective_super_res = "off".into();
    }
    // Only use raw D3D11 `nvidia-true-hdr` when combined with pure hardware `rtx_vsr` (never
    // stacked with SDR GLSL SR shaders like Anime4K/ArtCNN on 8-bit SDR displays, which causes
    // PQ/BT.2020 clipping & black holes). For all other modes, use our linear-light filmic
    // `biro_hdr_boost.glsl` OUTPUT shader which is SDR/HDR safe and compatible with VapourSynth.
    let uses_d3d11_true_hdr = req.rtx_hdr && effective_super_res == "rtx_vsr" && !uses_vapoursynth && hwdec_req != "sw";
    let hdr_shader_path = if req.rtx_hdr && !uses_d3d11_true_hdr {
        env.cache_root
            .map(|root| root.join("biro_hdr_boost.glsl"))
            .filter(|p| p.is_file())
            .or_else(|| {
                let fallback = env.shaders_dir.join("biro_hdr_boost.glsl");
                fallback.is_file().then_some(fallback)
            })
    } else {
        None
    };
    let effective_rtx_hdr = uses_d3d11_true_hdr || hdr_shader_path.is_some();
    if req.rtx_hdr && !effective_rtx_hdr {
        warnings.push("当前解码/滤镜链路无法同时应用 HDR 增强，保留普通色彩管理".into());
    }

    // Collect GLSL shaders in strict pass order:
    //   1) Pre-upscale purify: letterbox_purify.glsl, alpha_deblend_purify.glsl
    //   2) Super-resolution:   FSR / CAS+ / ArtCNN / Anime4K
    //   3) Output divider:     split_compare.glsl
    let mut active_shaders: Vec<String> = Vec::new();
    let mut shader_paths: Vec<PathBuf> = Vec::new();
    let letterbox_active = req.clean_letterbox
        || req.letterbox_top.unwrap_or(0.0) > 0.001
        || req.letterbox_bottom.unwrap_or(0.0) > 0.001;
    if letterbox_active {
        let lb = env.shaders_dir.join("letterbox_purify.glsl");
        if lb.is_file() {
            active_shaders.push("letterbox_purify.glsl".to_string());
            shader_paths.push(lb);
        }
    }
    if req.alpha_purify.as_ref().is_some_and(|a| a.enabled) {
        let ad = env.shaders_dir.join("alpha_deblend_purify.glsl");
        if ad.is_file() {
            active_shaders.push("alpha_deblend_purify.glsl".to_string());
            shader_paths.push(ad);
        }
    }
    let erase_armed = req.erase_enabled || !req.erase_boxes.is_empty();
    if erase_armed {
        let erase_path = env
            .cache_root
            .map(|root| root.join("biro_purify_erase.glsl"))
            .filter(|p| p.is_file())
            .or_else(|| {
                let fallback = env.shaders_dir.join("purify_erase.glsl");
                fallback.is_file().then_some(fallback)
            });
        if let Some(ep) = erase_path {
            active_shaders.push("purify_erase.glsl".to_string());
            shader_paths.push(ep);
        }
    }
    if effective_super_res != "rtx_vsr" && active_l4_vpy.is_none() {
        let list: &[&str] = match effective_super_res.as_str() {
            "fsr_easu" => &["FSR.glsl"],
            "cas_light" => &["cas.glsl"],
            "anime4k_small" => &["Biro_Anime4K_S_Guarded.glsl"],
            "anime4k_medium" => &["Biro_Anime4K_M_Guarded.glsl"],
            "anime4k_large" => &["Biro_Anime4K_L_Guarded.glsl"],
            "art_cnn_c4_f16" => &["ArtCNN_C4F16.glsl"],
            "art_cnn_c4_f32" => &["ArtCNN_C4F32.glsl"],
            _ => &[],
        };
        let selected_list: &[&str] = if list.iter().all(|f| env.shaders_dir.join(f).is_file()) {
            list
        } else {
            warnings.push(format!("超分着色器链不完整: {}，回退至基础缩放", list.join(", ")));
            if env.shaders_dir.join("FSR.glsl").is_file() {
                tier = "FSR".into();
                effective_super_res = "fsr_easu".into();
                &["FSR.glsl"]
            } else {
                tier = "off".into();
                effective_super_res = "off".into();
                &[]
            }
        };
        for f in selected_list {
            active_shaders.push((*f).to_string());
            shader_paths.push(env.shaders_dir.join(f));
        }
    }
    if let Some(hp) = hdr_shader_path {
        active_shaders.push("biro_hdr_boost.glsl".to_string());
        shader_paths.push(hp);
    }
    if req.split_compare.is_some() {
        let sp = env.shaders_dir.join("split_compare.glsl");
        if sp.is_file() {
            active_shaders.push("split_compare.glsl".to_string());
            shader_paths.push(sp);
        }
    }

    let wid = req.wid.filter(|w| *w > 0 && *w <= i64::from(u32::MAX))
        .ok_or_else(|| "仅支持 Biro 当前播放器内嵌原生视频宿主；外置窗口已禁用".to_string())?;
    let embedded = true;
    let mut args = vec![
        "--no-config".to_string(),
        "--load-scripts=no".to_string(),
        "--ytdl=no".to_string(),
        "--vo=gpu-next".to_string(),
        // Keep the same reconstruction baseline for every native mode, including off.
        // mpv gpu-next supports a conservative high-quality profile anti-ringing
        // strength of 0.6; do not sharpen already overshot Lanczos edges.
        "--scale-antiring=0.6".to_string(),
        format!("--input-ipc-server={PIPE_PATH}"),
        "--keep-open=yes".to_string(),
        "--cache=yes".to_string(),
        "--demuxer-max-bytes=256MiB".to_string(),
        "--demuxer-readahead-secs=25".to_string(),
        "--network-timeout=12".to_string(),
        "--demuxer-lavf-o=reconnect=1,reconnect_streamed=1,reconnect_delay_max=2,http_persistent=1".to_string(),
    ];
    args.extend(req.aspect_mode.launch_args());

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
    args.push("--force-window=no".to_string());

    if req.start_sec.is_finite() && req.start_sec > 0.0 {
        args.push(format!("--start={:.3}", req.start_sec));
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
    let lut_cube_path = resolve_lut_cube_path(env.shaders_dir, req.lut.as_str());
    if let Some(cube_path) = &lut_cube_path {
        args.push(format!("--lut={}", cube_path.to_string_lossy()));
        args.push("--lut-type=normalized".to_string());
    } else {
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
    }
    let mut shader_opts = build_glsl_shader_opts(
        req.split_compare,
        req.letterbox_top,
        req.letterbox_bottom,
        req.alpha_purify.as_ref(),
    );
    if erase_armed {
        let erase_opts = build_erase_shader_opts(req.erase_enabled, &req.erase_boxes);
        if !erase_opts.is_empty() {
            if !shader_opts.is_empty() { shader_opts.push(','); }
            shader_opts.push_str(&erase_opts);
        }
    }
    if let Some(sr_opt) = native_sr_strength_option(&effective_super_res, req.sr_strength) {
        if !shader_opts.is_empty() { shader_opts.push(','); }
        shader_opts.push_str(&sr_opt);
    }
    if !shader_opts.is_empty() {
        args.push(format!("--glsl-shader-opts={shader_opts}"));
    }
    if let Some(af) = audio_dsp_af_filter(req.audio_dsp.as_str()) {
        args.push(format!("--af={af}"));
    }

    // On Windows, native D3D11 + DXGI Flip-Model + d3d11va avoids hybrid-GPU Vulkan init latency
    // and CUDA->Vulkan stride corruption on non-mod16 streams while keeping full libplacebo/GLSL shader support.
    // When VapourSynth (RIFE 60fps / L4 ONNX) is active, use d3d11va-copy so mpv passes hardware-decoded
    // YUV frames directly into VapourSynth DirectML without zero-copy D3D11 surface rejection.
    let wants_vulkan = hwdec_req == "vulkan" && effective_super_res != "rtx_vsr" && !uses_d3d11_true_hdr;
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
        args.push("--hwdec-codecs=all".to_string());
        args.push("--vd-lavc-dr=yes".to_string());
        effective_hwdec = "d3d11va-copy (Vulkan 通用硬解)".to_string();
    } else {
        gpu_api = "d3d11".to_string();
        args.push("--gpu-api=d3d11".to_string());
        args.push("--d3d11-flip=yes".to_string());
        if uses_vapoursynth {
            args.push("--hwdec=d3d11va-copy".to_string());
            effective_hwdec = "d3d11va-copy (D3D11 / CPU 回读 + VapourSynth)".to_string();
        } else {
            args.push("--hwdec=d3d11va,nvdec-copy,d3d11va-copy,auto-safe".to_string());
            args.push("--d3d11va-zero-copy=yes".to_string());
            args.push("--hwdec-codecs=all".to_string());
            args.push("--vd-lavc-dr=yes".to_string());
            effective_hwdec = "d3d11va (D3D11 零拷贝硬解，1080P/2K/4K/8K)".to_string();
            let mut opts = Vec::new();
            if effective_super_res == "rtx_vsr" {
                opts.push("scaling-mode=nvidia");
                opts.push("scale=2");
            }
            if uses_d3d11_true_hdr {
                opts.push("nvidia-true-hdr");
                args.push("--tone-mapping=bt.2446a".to_string());
                args.push("--gamut-mapping-mode=perceptual".to_string());
                args.push("--hdr-compute-peak=no".to_string());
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

    // Temporal interpolation stays on source-sized frames; an explicitly selected
    // L4 spatial stage can consume the new cadence. Never upscale then downscale.
    if let Some(vpy) = active_rife_vpy {
        let vf = format_vapoursynth_vf(vpy);
        args.push(format!("--vf-append={vf}"));
        vf_entries.push(vf);
    }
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
        if gpu_api == "d3d11" {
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
        if effective_rtx_hdr {
            "mpv gpu-next (D3D11 + RTX VSR / HDR 已选)".to_string()
        } else {
            "mpv gpu-next (D3D11 + RTX VSR 已选)".to_string()
        }
    } else {
        if !shader_paths.is_empty() {
            let joined = shader_paths
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join(";");
            args.push(format!("--glsl-shaders={joined}"));
        }
        if effective_rtx_hdr {
            "mpv gpu-next (D3D11 + libplacebo + RTX HDR 已选)".to_string()
        } else if gpu_api == "d3d11" {
            "mpv gpu-next (D3D11 libplacebo)".to_string()
        } else {
            "mpv gpu-next (Vulkan libplacebo)".to_string()
        }
    };

    if let Some(vpy) = active_rife_vpy {
        args.push("--video-sync=display-resample".to_string());
        args.push("--blend-subtitles=no".to_string());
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
        args.push("--blend-subtitles=no".to_string());
    }

    Ok(ResolvedNativeLaunchPlan {
        tier,
        effective_super_res,
        effective_interp,
        effective_hwdec,
        gpu_api,
        uses_vapoursynth,
        effective_rtx_hdr,
        embedded,
        active_shaders,
        shader_paths,
        shader_opts,
        lut_cube_path,
        vf_entries,
        backend,
        warnings,
        args,
        vs_env_dir,
    })
}

fn selected_vs_backend(requested: &str, tensorrt_ready: bool) -> &'static str {
    let req_lc = requested.to_ascii_lowercase();
    if tensorrt_ready && matches!(req_lc.as_str(), "trt" | "tensorrt" | "auto" | "") {
        "tensorrt"
    } else {
        "directml"
    }
}

// Readback for an explicit *raw* browser-compatibility transition. This
// is not a native purification implementation. Only the currently authorized
// same source and actually observed original SDR geometry qualify.
fn purify_compat_original_signal(p:&std::collections::HashMap<String,Value>,source:&str)->Option<u8>{
    if p.get("path")?.as_str()?!=source||p.get("vo-configured")?.as_bool()!=Some(true)||p.get("current-vo")?.as_str()? !="gpu-next"{return None;}
    if !p.get("vf")?.as_array()?.is_empty()||!p.get("glsl-shaders")?.as_array()?.is_empty(){return None;}
    let raw=p.get("video-dec-params")?;
    let w=raw["w"].as_u64()?;let h=raw["h"].as_u64()?;
    let fps=p.get("container-fps")?.as_f64()?;
    if w==0||h==0||w.max(h)>640||w.min(h)>360||!fps.is_finite()||!(1.0..=30.0).contains(&fps){return None;}
    for k in ["video-dec-params","video-params","video-out-params"]{
        let v=p.get(k)?;let packing=v["pixelformat"].as_str()?;
        let fmt=if matches!(packing,"d3d11"|"d3d11va_vld"){v["hw-pixelformat"].as_str()?}else{packing};
        if !matches!(fmt,"nv12"|"yuv420p")||v["w"].as_u64()!=Some(w)||v["h"].as_u64()!=Some(h)||
           v["primaries"]!="bt.709"||v["colormatrix"]!="bt.709"||v["gamma"]!="bt.1886"||v["colorlevels"]!="limited"||
           v["chroma-location"]!="mpeg2/4/h264"||v["rotate"].as_i64()!=Some(0){return None;}
    }
    let tracks=p.get("track-list")?.as_array()?;
    let video:Vec<_>=tracks.iter().filter(|x|x["type"]=="video").collect();
    let audio:Vec<_>=tracks.iter().filter(|x|x["type"]=="audio").collect();
    if video.len()!=1||video[0]["codec"]!="h264"||video[0]["selected"]!=true||
       audio.len()>1||audio.iter().any(|x|x["codec"]!="aac"||x["selected"]!=true)||
       tracks.iter().any(|x|x["type"]=="sub"){return None;}
    Some(audio.len() as u8)
}

pub const ARTCNN_LIVE_KEYS:[&str;2]=["artcnn_dml_c4f16","artcnn_dml_c4f32"];
pub fn art_manual_allowed(key:&str,_manual:bool,_interp:&str,gpu:&str,w_h:Option<(u32,u32)>)->bool{
 cfg!(windows)&&ARTCNN_LIVE_KEYS.contains(&key)&&!gpu.trim().is_empty()&&w_h.is_none_or(|(w,h)|w>0&&h>0&&w.max(h)<=1920&&w.min(h)<=1080)
}
#[derive(Debug,Clone,Deserialize)]
pub struct ArtRelaunchReq{pub ticket:String,pub session_id:String,pub load_id:u64}
#[derive(Clone)]struct ArtReceipt{nonce:String,session:String,load:u64,wid:i64,path:String,mode:String,size:(u32,u32),at:std::time::Instant}
impl ArtReceipt{
 fn allows(&self,tag:&ArtRelaunchReq,path:&str,mode:&str,wid:i64,session:&str)->bool{
  self.at.elapsed()<std::time::Duration::from_secs(20)&&self.nonce==tag.ticket&&self.session==session&&self.session==tag.session_id&&self.load==tag.load_id&&self.wid==wid&&self.path==path&&self.mode==mode
 }
}
struct RunningMpv {
    art_receipt:Option<ArtReceipt>,
    child: Child,
    info: NativePlayerSessionInfo,
    vs_env_mounted: bool,
    media_origin: Option<url::Origin>,
    current_source: String, // private, bound to this authorized session only
    verified_vs: Option<vs_output::Bound>,
    lut_cube_path: Option<PathBuf>,
    shader_paths: Vec<PathBuf>,
    shader_opts: String,
    last_render_probe: Option<std::time::Instant>,
    clean_letterbox: bool,
    letterbox_top: Option<f32>,
    letterbox_bottom: Option<f32>,
    split_compare: Option<f64>,
    alpha_purify: Option<AlphaPurifyParams>,
    erase_enabled: bool,
    erase_boxes: Vec<[f32; 4]>,
}

#[derive(Clone, Default)]
pub struct NativeMpvController {
    inner: Arc<Mutex<Option<RunningMpv>>>,
    // Serialize lifecycle / full hot configurations, not high-frequency observations.
    configuration_lock: Arc<Mutex<()>>,
    reconfiguring: Arc<AtomicBool>,
}

impl NativeMpvController {
    pub fn new() -> Self {
        Self::default()
    }

    // An ArtCNN model cannot be selected on a cold guess. These dimensions
    // originate in the existing authenticated native media session only.
    pub fn art_relaunch_size(&self,req:&NativeLaunchReq)->Option<(u32,u32)>{
        self.art_ticket(req,false)
    }
    fn art_ticket(&self,req:&NativeLaunchReq,consume:bool)->Option<(u32,u32)>{
        let tag=req.art_relaunch.as_ref()?;let wid=req.wid?;
        if !req.art_manual_animation||!video_host_active(wid)||req.rtx_hdr||req.interp!="off"||crate::packs::artcnn_dml_id(&req.super_res).is_none(){return None;}
        let mut guard=self.inner.lock().ok()?;let run=guard.as_mut()?;
        let a=run.art_receipt.as_ref()?;
        if run.child.try_wait().ok()?.is_some()||!run.info.embedded||run.info.wid!=Some(wid)||run.current_source!=req.stream_url||
           !a.allows(tag,&req.stream_url,&req.super_res,wid,&run.info.session_id){return None;}
        let size=a.size;
        if consume{
           // Configuration lock held by launch(). Recheck the decoder now; a
           // stale/cross-file/mismatched live source cannot touch the old player.
           let now=query_mpv_properties(vs_output::ART_INPUT);
           let used=run.art_receipt.take()?;debug_assert_eq!(used.size,size);
           if vs_output::art_relaunch_signal(&now,&req.stream_url)!=Some(size){return None;}
        }
        Some(size)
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
        let Ok(_operation) = self.configuration_lock.lock() else { return false };
        self.stop_unlocked()
    }

    fn stop_for_host(&self, wid: i64) {
        // Host destruction must not wait for a shader compile / queued named-pipe
        // transaction on the UI thread. Take and terminate ONLY the child tied to
        // this HWND. The epoch invalidates queued reads and writes immediately.
        if let Ok(mut guard)=self.inner.lock() {
            if guard.as_ref().is_some_and(|run| run.info.wid == Some(wid)) {
                if let Some(mut run)=guard.take() {
                    // Keep the child's slot protected until its old pipe is invalidated
                    // and the old process terminated. A new launch waits for this short
                    // owned-child teardown, not for queued shader IPC.
                    ipc::invalidate();
                    let _=run.child.kill();
                    let _=run.child.wait();
                }
            }
        }
    }

    // Called only while configuration_lock is held. The shader driver may no
    // longer answer IPC: do not try another lengthy rollback/quit against it.
    // Atomically take only this exact owned embedded generation. A stale error
    // must never terminate another host/session.
    fn quarantine_render(&self, expected: &str, requested_sr: &str, requested_interp: &str, reason: &str) -> Value {
        let mut stopped = false;
        if let Ok(mut guard) = self.inner.lock() {
            if guard.as_ref().is_some_and(|run| run.info.embedded && run.info.session_id == expected) {
                if let Some(mut run) = guard.take() {
                    ipc::invalidate();
                    let _ = run.child.kill();
                    let _ = run.child.wait();
                    stopped = true;
                }
            }
        }
        json!({"ok":false,"applied":false,"running":false,"needs_relaunch":false,
            "recover_to_web":stopped,"stale":!stopped,"failed_session_id":expected,
            "failed_super_res":requested_sr,"failed_interp":requested_interp,"reason":reason})
    }

    fn stop_unlocked(&self) -> bool {
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(_) => return false,
        };
        if let Some(mut run) = guard.take() {
            let _ = send_mpv_ipc_json(&json!({ "command": ["quit"] }));
            let _ = run.child.kill();
            let _ = run.child.wait();
            ipc::invalidate();
            return true;
        }
        ipc::invalidate();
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
        let _operation = self.configuration_lock.lock().map_err(|_| "播放器配置锁不可用".to_string())?;
        let host_wid = req.wid.filter(|w| video_host_active(*w))
            .ok_or_else(|| "当前 Biro 播放器没有已确认的原生视频宿主；回到统一内置播放器".to_string())?;
        // Plan before stopping; missing exact files/backend must not kill a
        // functioning original. The final ticket check is atomic with replacement.
        let plan = resolve_native_launch_plan(env, req)?;
        self.stop_unlocked();

        // The pack gate is responsible for verifying the executable and all adjacent
        // runtime files. Do not inherit unrelated user configuration or script search paths.
        let absolute_mpv = std::fs::canonicalize(mpv_exe).map_err(|e| format!("无法定位核验播放器: {e}"))?;
        let mpv_dir = absolute_mpv.parent().ok_or_else(|| "播放器目录无效".to_string())?;
        let mut cmd = Command::new(&absolute_mpv);
        cmd.current_dir(mpv_dir);
        // Cold start only the authorized original source in the owned video host.
        // No guessed client color or data from a previous session reaches the script.
        cmd.args(plan.args.iter().filter(|a|!(plan.uses_vapoursynth && a.starts_with("--vf-append=vapoursynth="))));
        cmd.arg("--cache-on-disk=no");
        if let Some(dir) = env.cache_root.and_then(prepare_native_shader_cache) {
            cmd.arg("--gpu-shader-cache=yes").arg(format!("--gpu-shader-cache-dir={}", dir.display()));
            // Separate ICC disk cache is unnecessary for this path.
            cmd.arg("--icc-cache=no");
        } else {
            cmd.arg("--gpu-shader-cache=no").arg("--icc-cache=no");
        }
        for key in ["MPV_HOME", "PYTHONPATH", "PYTHONHOME", "PYTHONSTARTUP", "PYTHONUSERBASE",
                    "LUA_PATH", "LUA_CPATH", "LUA_INIT", "VAPOURSYNTH_PLUGIN_PATH",
                    "VS_PLUGIN_PATH", "VK_LAYER_PATH", "VK_INSTANCE_LAYERS",
                    "VK_ADD_LAYER_PATH", "VK_DRIVER_FILES", "VK_ICD_FILENAMES"] {
            cmd.env_remove(key);
        }
        cmd.env("PYTHONNOUSERSITE", "1");
        cmd.env("PYTHONDONTWRITEBYTECODE", "1");
        #[cfg(windows)]
        let mut runtime_paths: Vec<PathBuf> = {
            let root = std::env::var_os("SystemRoot").map(PathBuf::from)
                .ok_or_else(|| "Windows SystemRoot 不可用".to_string())?;
            vec![mpv_dir.to_path_buf(), root.join("System32"), root]
        };
        #[cfg(windows)]
        let preferred_gpu = core_hw::probe_preferred_dxgi_adapter();
        #[cfg(windows)]
        let gpu_identity = preferred_gpu.as_ref().and_then(|g| serde_json::to_value(g).ok());
        #[cfg(not(windows))]
        let gpu_identity = None;
        #[cfg(windows)]
        if let Some(g) = preferred_gpu.as_ref() {
            if plan.gpu_api == "d3d11" && (plan.uses_vapoursynth || plan.effective_super_res == "rtx_vsr" || plan.effective_rtx_hdr) {
                cmd.arg(format!("--d3d11-adapter={}", g.gpu_name));
            }
            cmd.env("BIRO_DML_DEVICE_ID", g.adapter_index.to_string());
        }
        cmd.env("BIRO_TARGET_FPS", "60");

        // Always mount Portable VapourSynth + VS-ORT + optional NVIDIA TensorRT (vstrt) DLLs
        // so live IPC vf hot-swapping into RIFE / Real-ESRGAN / SPAN / AnimeJaNai works with zero restarts.
        let mut vs_env_mounted = false;
        let requested_vs_backend = match req.vs_backend.trim().to_ascii_lowercase().as_str() {
            "tensorrt" | "trt" => "tensorrt",
            "directml" | "dml" => "directml",
            _ => "auto",
        };
        let effective_vs_backend = selected_vs_backend(requested_vs_backend, env.tensorrt_ready).to_string();
        let mut warnings = plan.warnings.clone();
        if requested_vs_backend == "tensorrt" && effective_vs_backend != "tensorrt" {
            warnings.push("TensorRT CUDA 设备序号尚未显式确认，使用 DirectML 路径".into());
        }
        if let Some(vs_dir) = &plan.vs_env_dir {
            if vs_dir.is_dir() {
                let plugins_dir = vs_dir.join("vs-plugins");
                let vsort_dir = plugins_dir.join("vsort");
                let vstrt_dir = plugins_dir.join("vstrt");
                #[cfg(windows)]
                {
                    // Only mount the verified VS runtime directories from NativeLaunchEnv.
                    runtime_paths.splice(1..1, [vs_dir.to_path_buf(), plugins_dir, vstrt_dir, vsort_dir]);
                }
                cmd.env("PYTHONHOME", vs_dir);
                cmd.env("BIRO_VS_BACKEND", &effective_vs_backend);
                if let Some(trt_dir) = env.tensorrt_plugins_dir.filter(|p| p.is_dir()) {
                    cmd.env("BIRO_TRT_PLUGINS_DIR", trt_dir);
                    if let Some(cache_root) = env.cache_root {
                        let trt_cache = cache_root.join("trt_engine_cache");
                        let _ = std::fs::create_dir_all(&trt_cache);
                        cmd.env("BIRO_TRT_CACHE_DIR", trt_cache);
                    }
                    #[cfg(windows)]
                    {
                        let mut trt_paths = vec![trt_dir.to_path_buf()];
                        let cuda_sub = trt_dir.join("vsmlrt-cuda");
                        if cuda_sub.is_dir() { trt_paths.push(cuda_sub); }
                        let vstrt_sub = trt_dir.join("vstrt");
                        if vstrt_sub.is_dir() { trt_paths.push(vstrt_sub); }
                        runtime_paths.splice(1..1, trt_paths);
                    }
                }
                vs_env_mounted = true;
            }
        }

        #[cfg(windows)]
        cmd.env("PATH", std::env::join_paths(&runtime_paths)
            .map_err(|_| "核验运行时路径无法组成 PATH".to_string())?);
        if !video_host_active(host_wid) {
            return Err("当前原生视频宿主已经关闭，启动已取消".into());
        }
        cmd.arg("--").arg(&req.stream_url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动原生 mpv GPU 引擎失败: {e}"))?;
        if !video_host_active(host_wid) {
            let _=child.kill();let _=child.wait();ipc::invalidate();
            return Err("Biro 内嵌宿主已关闭，原生进程已取消".into());
        }

        let mut vs_fallback_warning: Option<String> = None;
        let verified_vs=if plan.uses_vapoursynth {
            let result=(||{
                let end=ipc::reconfigure_deadline();
                let bound=loop {
                    if !video_host_active(host_wid)||child.try_wait().ok().flatten().is_some()||std::time::Instant::now()>=end{return Err("当前片源色彩/帧率不适配 AI 模型，已保留原生 GPU 播放".to_string());}
                    let observed=ipc::reconfigure_properties(vs_output::input_keys(crate::packs::artcnn_dml_id(&plan.effective_super_res).is_some()),end);
                    if let Some(b)=vs_output::bind(&observed,&req.stream_url,env,&plan){break b;}
                    std::thread::sleep(std::time::Duration::from_millis(60));
                };
                let end=std::time::Instant::now()+std::time::Duration::from_secs(25);
                ipc::reconfigure(vec![json!(["set_property","vf",bound.chain()])],end)?;
                if !vs_output::confirm(&bound,end,||video_host_active(host_wid)){
                    let _=ipc::commands(vec![json!(["set_property","vf",""])]);
                    return Err("AI 模型初始化超时或不兼容当前片源，已回退原生 GPU 着色器播放".into());
                }
                Ok(bound)
            })();
            match result {
                Ok(b)=>Some(b),
                Err(e)=>{
                    // Never kill the working native mpv session when optional VapourSynth fails!
                    if !video_host_active(host_wid)||child.try_wait().ok().flatten().is_some(){
                        let _=child.kill();let _=child.wait();ipc::invalidate();
                        return Err(e);
                    }
                    let _=ipc::commands(vec![json!(["set_property","vf",""])]);
                    vs_fallback_warning=Some(e);
                    None
                }
            }
        }else{None};
        if let Some(w)=vs_fallback_warning { warnings.push(w); }
        let observed_spatial=verified_vs.as_ref().is_some_and(|b|b.spatial());
        let observed_temporal=verified_vs.as_ref().is_some_and(|b|b.temporal());
        let info = NativePlayerSessionInfo {
            session_id: format!("mpv-{}-{}", std::process::id(), SESSION_SEQUENCE.fetch_add(1, Ordering::Relaxed)),
            requested_aspect_mode: req.aspect_mode,
            effective_aspect_mode: None,
            running: true,
            embedded: plan.embedded,
            wid: if plan.embedded { req.wid } else { None },
            title: req.title.clone(),
            tier: plan.tier,
            super_res: req.super_res.clone(),
            effective_super_res: plan.effective_super_res.clone(),
            requested_sr_strength: normalized_sr_strength(req.sr_strength),
            effective_sr_strength: None,
            observed_super_res: observed_spatial.then(||plan.effective_super_res.clone()),
            observed_interp: observed_temporal.then(||plan.effective_interp.clone()),
            observed_generated_fps: observed_temporal.then_some(60),
            interp: req.interp.clone(),
            effective_interp: plan.effective_interp,
            hwdec_mode: req.hwdec_mode.clone(),
            effective_hwdec: plan.effective_hwdec,
            gpu_api: plan.gpu_api,
            uses_vapoursynth: plan.uses_vapoursynth,
            rtx_hdr: req.rtx_hdr,
            effective_rtx_hdr: plan.effective_rtx_hdr,
            runtime_confirmed: false,
            requested_native_brightness_offset: 0,
            effective_native_brightness_offset: None,
            native_brightness_supported: false,
            gpu_identity,
            deband: req.deband,
            lut: req.lut.clone(),
            audio_dsp: req.audio_dsp.clone(),
            active_shaders: plan.active_shaders,
            backend: plan.backend,
            vs_backend: effective_vs_backend,
            warnings,
        };

        let Ok(host_registry)=native_video_hosts().lock() else {
            let _=child.kill();let _=child.wait();ipc::invalidate();
            return Err("原生宿主状态不可用，已取消启动".into());
        };
        if host_registry.get(&host_wid)!=Some(&true) || !is_own_native_video_hwnd(host_wid) {
            let _=child.kill();let _=child.wait();ipc::invalidate();
            return Err("Biro 内嵌宿主已失效，原生进程已取消".into());
        }
        if let Ok(mut g) = self.inner.lock() {
            *g = Some(RunningMpv {
                child,
                info: info.clone(),
                vs_env_mounted,
                art_receipt:None,current_source:req.stream_url.clone(),
                verified_vs,
                media_origin: url::Url::parse(&req.stream_url).ok().map(|u| u.origin()),
                lut_cube_path: plan.lut_cube_path,
                shader_paths: plan.shader_paths,
                shader_opts: plan.shader_opts,
                last_render_probe: None,
                clean_letterbox: req.clean_letterbox,
                letterbox_top: req.letterbox_top,
                letterbox_bottom: req.letterbox_bottom,
                split_compare: req.split_compare,
                alpha_purify: req.alpha_purify.clone(),
                erase_enabled: req.erase_enabled,
                erase_boxes: req.erase_boxes.clone(),
            });
        } else {
            let _=child.kill();let _=child.wait();ipc::invalidate();
            return Err("原生播放器状态不可用，已取消启动".into());
        }
        drop(host_registry);
        Ok(info)
    }

    // Hold the lifecycle lock until the IPC reply/readback is complete. A command
    // from a previous session must never reach the next child on the shared pipe.
    fn current_public_session(&self, expected: &str) -> Result<(i64, Option<url::Origin>), String> {
        let mut guard = self.inner.lock().map_err(|_| "播放器状态锁不可用".to_string())?;
        let run = guard.as_mut().ok_or_else(|| "播放器未运行".to_string())?;
        if expected.is_empty() || run.info.session_id != expected || !run.info.embedded
            || !matches!(run.child.try_wait(), Ok(None)) {
            return Err("native playback session changed; operation cancelled".into());
        }
        let wid = run.info.wid.filter(|w| video_host_active(*w))
            .ok_or_else(|| "当前 Biro 播放器宿主未确认".to_string())?;
        Ok((wid, run.media_origin.clone()))
    }

    pub fn stop_confirmed_session(&self, expected: &str) -> Result<bool, String> {
        let _operation = self.configuration_lock.lock().map_err(|_| "播放器配置锁不可用".to_string())?;
        self.current_public_session(expected)?;
        Ok(self.stop_unlocked())
    }

    pub fn send_command(&self, command: Value, expected_session_id: &str) -> Result<Value, String> {
        let _operation = self.configuration_lock.lock().map_err(|_| "播放器配置锁不可用".to_string())?;
        let (wid, media_origin) = self.current_public_session(expected_session_id)?;
        if !allowed_public_command(&command, media_origin.as_ref()) {
            return Err("原生播放器仅接受已支持的播放控制与本机字幕".to_string());
        }
        let args = command.as_array().ok_or_else(|| "invalid command".to_string())?;
        let track_request = if args[0].as_str() == Some("set_property") {
            match args[1].as_str() { Some("aid") => Some(("aid", "audio", &args[2])),
                Some("sid") => Some(("sid", "sub", &args[2])), _ => None }
        } else { None };
        if let Some((_, kind, wanted)) = track_request {
            let props = query_mpv_properties(&["track-list"]);
            if !valid_current_track_request(props.get("track-list"), kind, wanted) {
                return Err("所选轨道不存在于当前原生播放会话".into());
            }
        }
        if !video_host_active(wid) { return Err("原生播放宿主已变更".into()); }
        let mut reply = send_mpv_ipc_json(&json!({ "command": command }))?;
        if reply.get("error").and_then(Value::as_str) != Some("success") {
            return Err("原生播放控制未确认".into());
        }
        if let Some((property, kind, wanted)) = track_request {
            let props = query_mpv_properties(&[property, "track-list"]);
            let actual = confirmed_current_track(props.get("track-list"), kind, wanted, props.get(property))
                .ok_or_else(|| "原生轨道切换未获实际回读确认".to_string())?;
            reply["confirmed_track"] = actual;
        } else if args[0].as_str() == Some("sub-add") {
            let props = query_mpv_properties(&["sid", "track-list"]);
            let actual = confirmed_current_track(props.get("track-list"), "sub", &json!("auto"), props.get("sid"))
                .filter(|id| id.as_u64().is_some() && props.get("track-list").and_then(Value::as_array).is_some_and(|list|
                    list.iter().any(|t| t.get("id").and_then(track_number) == id.as_u64()
                        && t.get("external-filename").and_then(Value::as_str) == args[1].as_str())))
                .ok_or_else(|| "原生字幕挂载未获实际回读确认".to_string())?;
            reply["confirmed_track"] = actual;
        }
        self.current_public_session(expected_session_id)?;
        reply["session_id"] = json!(expected_session_id);
        Ok(reply)
    }

    /// Queries real-time mpv `osd-dimensions` (`w, h, ml, mr, mt, mb`) over Named Pipe IPC
    /// so UI selection rectangles can be bijectively mapped onto the active video UV area.
    #[allow(dead_code)]
    pub fn query_osd_dimensions(&self) -> Option<OsdDimensions> {
        {
            let mut guard = self.inner.lock().ok()?;
            let run = guard.as_mut()?;
            if let Ok(Some(_)) = run.child.try_wait() {
                *guard = None;
                return None;
            }
        }
        let props = query_mpv_properties(&["osd-dimensions"]);
        props.get("osd-dimensions").and_then(parse_osd_dimensions)
    }

    /// Hot-updates GLSL shaders, unified `glsl-shader-opts` (split_pos, letterbox, zero-copy
    /// alpha deblend), `vf` chains (RTX VSR 2x, RTX True HDR, VapourSynth RIFE / L4 ONNX),
    /// deband, 3D `.cube` LUT / EQ fallback, speed, volume, or mute over IPC without restarting mpv.
    /// Returns `needs_relaunch: true` only when `gpu_api` or `hwdec_mode` changes (or if VapourSynth
    /// was installed after mpv launched without `PYTHONHOME`/`PATH` pre-mounted).
    pub fn hot_update(
        &self,
        env: &NativeLaunchEnv<'_>,
        upd: &NativeHotUpdateReq,
    ) -> Result<Value, String> {
        let _operation = self.configuration_lock.lock().map_err(|_| "播放器配置锁不可用".to_string())?;
        let (
            cur,
            vs_env_mounted,
            prev_lb,
            prev_lb_top,
            prev_lb_bot,
            prev_split,
            prev_alpha_purify,
            prev_erase_enabled,
            prev_erase_boxes,
            prev_lut_cube_path,
            prev_shader_paths,
            prev_shader_opts,
            current_source,previous_vs,
        ) = {
            let mut guard = self.inner.lock().map_err(|_| "锁不可用".to_string())?;
            let Some(run) = guard.as_mut() else {
                return Ok(json!({ "applied": false, "running": false, "needs_relaunch": false }));
            };
            if let Ok(Some(_)) = run.child.try_wait() {
                *guard = None;
                return Ok(json!({ "applied": false, "running": false, "needs_relaunch": false }));
            }
            (
                run.info.clone(),
                run.vs_env_mounted,
                run.clean_letterbox,
                run.letterbox_top,
                run.letterbox_bottom,
                run.split_compare,
                run.alpha_purify.clone(),
                run.erase_enabled,
                run.erase_boxes.clone(),
                run.lut_cube_path.clone(),
                run.shader_paths.clone(),
                run.shader_opts.clone(),
                run.current_source.clone(),run.verified_vs.clone(),
            )
        };

        if !cur.wid.is_some_and(video_host_active) {
            self.stop_unlocked();
            return Err("Biro 内嵌视频宿主已经关闭".into());
        }
        if upd.expected_session_id.as_deref() != Some(cur.session_id.as_str()) {
            return Err("native playback session changed; update cancelled".into());
        }
        let next_aspect = upd.aspect_mode.unwrap_or(cur.requested_aspect_mode);
        let next_sr = upd.super_res.clone().unwrap_or_else(|| cur.super_res.clone());
        let next_sr_strength = normalized_sr_strength(upd.sr_strength.unwrap_or(cur.requested_sr_strength));
        let next_interp = upd.interp.clone().unwrap_or_else(|| cur.interp.clone());
        let next_rtx_hdr = upd.rtx_hdr.unwrap_or(cur.rtx_hdr);
        let next_hwdec = upd.hwdec_mode.clone().unwrap_or_else(|| cur.hwdec_mode.clone());
        let next_deband = upd.deband.unwrap_or(cur.deband);
        let next_lut = upd.lut.clone().unwrap_or_else(|| cur.lut.clone());
        if let Some(offset) = upd.native_brightness_offset {
            if upd.expected_session_id.as_deref() != Some(cur.session_id.as_str()) {
                return Err("原生亮度操作必须确认当前播放会话".into());
            }
            if !(-50..=30).contains(&offset) {
                return Err("原生画面亮度校正范围 -50 至 +30".into());
            }
            if next_rtx_hdr || !native_brightness_supported(&query_mpv_properties(NATIVE_BRIGHTNESS_PROPERTIES)) {
                return Err("当前原生输出/HDR 色彩路径不支持已核验的 SDR 亮度校正".into());
            }
        }
        let next_brightness_offset = if next_rtx_hdr { 0 } else {
            upd.native_brightness_offset.unwrap_or(cur.requested_native_brightness_offset)
        };
        let next_lb = upd.clean_letterbox.unwrap_or(prev_lb);
        let next_lb_top = upd.letterbox_top.or(prev_lb_top);
        let next_lb_bot = upd.letterbox_bottom.or(prev_lb_bot);
        let next_split = match upd.split_compare {
            Some(v) => v,
            None => prev_split,
        };
        let next_alpha_purify = match &upd.alpha_purify {
            Some(v) => Some(v.clone()),
            None => prev_alpha_purify,
        };
        let next_erase_enabled = upd.erase_enabled.unwrap_or(prev_erase_enabled);
        let next_erase_boxes = match &upd.erase_boxes {
            Some(v) => v.clone(),
            None => prev_erase_boxes,
        };
        let next_audio_dsp = upd.audio_dsp.clone().unwrap_or_else(|| cur.audio_dsp.clone());
        let next_vs_backend = upd.vs_backend.clone().unwrap_or_else(|| cur.vs_backend.clone());

        let probe_req = NativeLaunchReq {
            art_relaunch:None,source_size_hint:None,
            art_manual_animation:upd.art_manual_animation||(upd.super_res.is_none()&&cur.observed_super_res.as_deref()==Some(cur.super_res.as_str())),
            span_manual_animation:false,
            stream_url: String::new(),
            title: cur.title.clone(),
            start_sec: 0.0,
            aspect_mode: next_aspect,
            super_res: next_sr.clone(),
            sr_strength: next_sr_strength,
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
            letterbox_top: next_lb_top,
            letterbox_bottom: next_lb_bot,
            alpha_purify: next_alpha_purify.clone(),
            erase_enabled: next_erase_enabled,
            erase_boxes: next_erase_boxes.clone(),
            split_compare: next_split,
            audio_dsp: next_audio_dsp.clone(),
            vs_backend: next_vs_backend.clone(),
        };
        if let Ok(mut guard)=self.inner.lock(){if let Some(run)=guard.as_mut(){run.art_receipt=None;}}
        let plan = resolve_native_launch_plan(env, &probe_req)?;

        let desired_eff_backend = selected_vs_backend(&next_vs_backend, env.tensorrt_ready);
        // Zero-restart live IPC switching across Off / FSR / Anime4K / ArtCNN / RTX VSR 2x / RTX HDR /
        // Alpha Deblend / Letterbox Purify / VapourSynth RIFE 60fps / SPAN / APISR!
        // Only relaunch when gpu_api, hwdec_mode, or VapourSynth env mount / backend changes.
        let structural_change = plan.gpu_api != cur.gpu_api
            || next_hwdec != cur.hwdec_mode
            || (plan.uses_vapoursynth && !vs_env_mounted)
            || (plan.uses_vapoursynth && desired_eff_backend != cur.vs_backend);
        if structural_change {
            self.current_public_session(&cur.session_id)?;
            return Ok(json!({
                "applied": false,
                "running": true,
                "needs_relaunch": true,
                "session": cur,
                "warnings": plan.warnings,
            }));
        }

        let mut commands: Vec<Value> = Vec::new();
        if let Some(mode) = upd.aspect_mode {
            commands.extend(mode.commands());
        }
        // Apply live `hwdec` + `vf` filter chain (empty, d3d11vpp RTX VSR 2x/HDR, and/or vapoursynth=file="...")
        // without restarting mpv.exe. Switch hwdec between d3d11va-copy (for VapourSynth) and d3d11va (for d3d11vpp).
        let vf_changed = plan.effective_super_res != cur.effective_super_res
            || plan.effective_interp != cur.effective_interp
            || (plan.effective_rtx_hdr != cur.effective_rtx_hdr && (plan.effective_super_res == "rtx_vsr" || cur.effective_super_res == "rtx_vsr"));
        let mut vs=if !plan.uses_vapoursynth{None}else if vf_changed||previous_vs.is_none(){
            let p=query_mpv_properties(vs_output::input_keys(crate::packs::artcnn_dml_id(&plan.effective_super_res).is_some()));
            vs_output::bind(&p,&current_source,env,&plan)
        }else{previous_vs};
        let mut plan_warnings = plan.warnings.clone();
        if plan.uses_vapoursynth && vs.is_none() {
            plan_warnings.push("当前片源格式暂不支持 VapourSynth 模型，已保留原生 GPU 渲染".into());
        }
        if vf_changed {
            if plan.gpu_api == "d3d11" && next_hwdec != "sw" {
                let target_hwdec = if plan.uses_vapoursynth {
                    "d3d11va-copy"
                } else {
                    "d3d11va,nvdec-copy,d3d11va-copy,auto-safe"
                };
                if !plan.uses_vapoursynth {
                    commands.push(json!(["set_property", "vf", ""]));
                    commands.push(json!(["set_property", "hwdec", target_hwdec]));
                } else {
                    commands.push(json!(["set_property", "hwdec", target_hwdec]));
                }
            }
            let vf_str = vs.as_ref().map(|b|b.chain()).unwrap_or_else(||plan.vf_entries.join(","));
            commands.push(json!(["set_property", "vf", vf_str]));
        }

        // Apply live GLSL shader chain update when SR / letterbox / alpha_purify / split changed
        let shader_chain_touched = plan.shader_paths != prev_shader_paths;
        let shader_options_changed = plan.shader_opts != prev_shader_opts;
        if shader_chain_touched {
            let shader_list: Vec<String> = plan
                .shader_paths
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            commands.push(json!(["set_property", "glsl-shaders", shader_list]));
        }
        if shader_chain_touched || shader_options_changed {
            commands.push(json!(["set_property", "glsl-shader-opts", plan.shader_opts]));
        }
        if next_audio_dsp != cur.audio_dsp {
            let af_val = audio_dsp_af_filter(next_audio_dsp.as_str()).unwrap_or("");
            commands.push(json!(["set_property", "af", af_val]));
        }
        if next_deband != cur.deband {
            commands.push(json!(["set_property", "deband", next_deband]));
        }
        // A generic enhancement update includes the current LUT in many callers.
        // Avoid rewriting unchanged color properties or resetting independent brightness.
        let lut_changed = next_lut != cur.lut || plan.lut_cube_path != prev_lut_cube_path;
        let next_brightness_value = native_brightness_baseline(&next_lut, plan.lut_cube_path.is_some()) + next_brightness_offset;
        if lut_changed {
            if let Some(cube_path) = &plan.lut_cube_path {
                commands.push(json!(["set_property", "contrast", 0]));
                commands.push(json!(["set_property", "saturation", 0]));
                commands.push(json!(["set_property", "gamma", 0]));
                commands.push(json!(["set_property", "brightness", next_brightness_value]));
                commands.push(json!([
                    "set_property",
                    "lut",
                    cube_path.to_string_lossy().to_string()
                ]));
                commands.push(json!(["set_property", "lut-type", "normalized"]));
            } else {
                commands.push(json!(["set_property", "lut", ""]));
                let (c, s, g, _) = lut_eq_params(next_lut.as_str());
                commands.push(json!(["set_property", "contrast", c]));
                commands.push(json!(["set_property", "saturation", s]));
                commands.push(json!(["set_property", "gamma", g]));
                commands.push(json!(["set_property", "brightness", next_brightness_value]));
            }
        } else if next_brightness_offset != cur.requested_native_brightness_offset || upd.native_brightness_offset.is_some() {
            commands.push(json!(["set_property", "brightness", next_brightness_value]));
        }
        if plan.effective_interp != cur.effective_interp {
            let (sync_mode, interp_flag) = match plan.effective_interp.as_str() {
                "rife_v4_25_lite" | "rife_v4_26_heavy" => ("display-resample", false),
                "display_resample" => ("display-resample", true),
                _ => ("audio", false),
            };
            commands.push(json!(["set_property", "video-sync", sync_mode]));
            commands.push(json!(["set_property", "interpolation", interp_flag]));
            if plan.effective_interp != "off" {
                commands.push(json!(["set_property", "blend-subtitles", "no"]));
            }
        }
        if let Some(spd) = upd.speed.filter(|v| v.is_finite()) {
            commands.push(json!(["set_property", "speed", spd.clamp(0.25, 4.0)]));
        }
        if let Some(vol) = upd.volume.filter(|v| v.is_finite()) {
            commands.push(json!(["set_property", "volume", vol.clamp(0.0, 100.0)]));
        }
        if let Some(m) = upd.muted {
            commands.push(json!(["set_property", "mute", m]));
        }

        // Confirm command replies before committing configured values; preserve old
        // properties on a partial hot-update failure whenever mpv supports rollback.
        let mut touched: Vec<String> = commands.iter()
            .filter_map(|cmd| cmd.get(1).and_then(Value::as_str).map(str::to_string))
            .collect();
        touched.sort();
        touched.dedup();
        let names = touched.iter().map(String::as_str).collect::<Vec<_>>();
        let heavy = shader_chain_touched || vf_changed || (upd.sr_strength.is_some() && shader_options_changed);
        let previous = if heavy { std::collections::HashMap::new() } else { query_mpv_properties(&names) };
        let deadline = if vs.is_some() {
            std::time::Instant::now() + std::time::Duration::from_secs(25)
        } else {
            ipc::reconfigure_deadline()
        };
        let _render_guard = if heavy {
            self.reconfiguring.store(true, Ordering::Release);
            Some(RenderReconfigGuard(&self.reconfiguring))
        } else { None };
        let result = if heavy { ipc::reconfigure(commands, deadline) } else { ipc::commands(commands) };
        if let Err(error) = result {
            if heavy {
                return Ok(self.quarantine_render(&cur.session_id, &next_sr, &next_interp, "native_reconfigure_command_failed"));
            }
            let restore = previous.iter().map(|(prop, value)| json!(["set_property", prop, value])).collect::<Vec<_>>();
            let complete = restore.len() == touched.len();
            let restored = ipc::commands(restore).is_ok();
            let restored = restored && complete;
            return Err(format!("{error}；{}", if restored { "已恢复原配置" } else { "部分状态无法确认，请重新切换播放器" }));
        }
        let mut evidence_names = vec!["vf","glsl-shaders","glsl-shader-opts","hwdec-current","current-vo","vo-configured",
            "video-params/w","video-params/h","video-out-params/w","video-out-params/h","video-params/gamma","video-out-params/gamma","brightness"];
        let probe_sr=heavy || shader_options_changed || cur.observed_super_res.is_none();
        if probe_sr {evidence_names.push("vo-passes");}
        if heavy { evidence_names.extend_from_slice(ASPECT_PROPERTIES); evidence_names.sort_unstable(); evidence_names.dedup(); }
        let confirmed_state = if heavy {
            // A successful set-property reply can precede libplacebo compilation
            // by several frames. Wait only within the same total 8s budget and
            // verify the current actual pass/option, not the requested enum.
            loop {
                if self.current_public_session(&cur.session_id).is_err() {
                    return Ok(json!({"ok":false,"applied":false,"running":false,"stale":true,"reason":"native_session_changed"}));
                }
                let props = ipc::reconfigure_properties(&evidence_names, deadline);
                if native_render_activation_confirmed(&plan.effective_super_res, &props, next_sr_strength, upd.sr_strength.is_some()) {
                    break props;
                }
                let left=deadline.saturating_duration_since(std::time::Instant::now());
                if left<=std::time::Duration::from_millis(100) || props.is_empty() {
                    let reason = if !native_render_health_confirmed(&props) { "native_render_confirmation_timeout" } else { "native_render_unconfirmed" };
                    return Ok(self.quarantine_render(&cur.session_id, &next_sr, &next_interp, reason));
                }
                std::thread::sleep(std::time::Duration::from_millis(75).min(left));
            }
        } else { query_mpv_properties(&evidence_names) };
        if vf_changed && vs.is_some() {
            let b = vs.as_ref().unwrap();
            if !vs_output::confirm(b,deadline,||self.current_public_session(&cur.session_id).is_ok()){
                // Roll back vf cleanly without killing the live native mpv session!
                let _ = ipc::commands(vec![json!(["set_property", "vf", ""])]);
                vs = None;
                plan_warnings.push("AI 模型未在当前片源生效，已自动保持原生 GPU 着色器播放".into());
            }
        }
        let brightness_props = &confirmed_state;
        let brightness_supported = !next_rtx_hdr && native_brightness_supported(brightness_props);
        let brightness_effective = brightness_supported && brightness_props.get("brightness").and_then(Value::as_f64)
            .is_some_and(|v| (v - f64::from(next_brightness_value)).abs() < 0.01);
        if upd.native_brightness_offset.is_some() && !brightness_effective {
            if heavy {
                return Ok(self.quarantine_render(&cur.session_id, &next_sr, &next_interp, "native_render_unconfirmed"));
            }
            let restore = previous.iter().map(|(prop,value)|json!(["set_property",prop,value])).collect::<Vec<_>>();
            let _ = ipc::commands(restore);
            return Err("原生播放亮度回读未确认，未保存调整".into());
        }
        let vs_rolled_back = plan.uses_vapoursynth && vs.is_none();
        let committed_uses_vs = plan.uses_vapoursynth && !vs_rolled_back;
        let committed_eff_sr = if vs_rolled_back && matches!(plan.effective_super_res.as_str(), "span_onnx" | "real_esrgan_onnx" | "apisr_onnx" | "animejanai_onnx" | "art_cnn_c4_f16_dml" | "art_cnn_c4_f32_dml") {
            "off".to_string()
        } else {
            plan.effective_super_res.clone()
        };
        let committed_eff_interp = if vs_rolled_back && plan.effective_interp.starts_with("rife_") {
            "off".to_string()
        } else {
            plan.effective_interp.clone()
        };
        let committed_tier = if vs_rolled_back && committed_eff_sr == "off" {
            "off".to_string()
        } else {
            plan.tier.clone()
        };
        let observed_sr = if vs.as_ref().is_some_and(|b|b.spatial()){Some(committed_eff_sr.clone())}else if probe_sr {observed_native_sr(&committed_eff_sr,&confirmed_state)} else {cur.observed_super_res.clone()};
        let effective_sr_strength = if observed_sr.is_some() && native_sr_strength_option(&committed_eff_sr, next_sr_strength)
            .is_some_and(|expected| shader_option_confirmed(&expected, confirmed_state.get("glsl-shader-opts"))) { Some(next_sr_strength) } else { None };
        let observed_mode = if heavy { observed_aspect_mode(&confirmed_state) } else { observed_aspect_mode(&query_mpv_properties(ASPECT_PROPERTIES)) };
        let runtime_confirmed = confirmed_state.contains_key("vf") && confirmed_state.contains_key("hwdec-current");
        let updated = if let Ok(mut guard) = self.inner.lock() {
            if let Some(run) = guard.as_mut() {
                run.info.tier = committed_tier;
                run.info.requested_aspect_mode = next_aspect;
                run.info.effective_aspect_mode = observed_mode;
                run.info.super_res = next_sr;
                run.info.effective_super_res = committed_eff_sr;
                run.info.requested_sr_strength = next_sr_strength;
                run.info.effective_sr_strength = effective_sr_strength;
                run.info.observed_super_res = observed_sr;
                run.shader_paths = plan.shader_paths;
                run.shader_opts = plan.shader_opts;
                if probe_sr {run.last_render_probe=Some(std::time::Instant::now());}
                run.info.observed_interp=vs.as_ref().filter(|b|b.temporal()).map(|_|committed_eff_interp.clone());
                run.info.observed_generated_fps=run.info.observed_interp.as_ref().map(|_|60);
                run.verified_vs=vs;
                run.info.interp = next_interp;
                run.info.effective_interp = committed_eff_interp;
                run.info.uses_vapoursynth = committed_uses_vs;
                run.info.rtx_hdr = next_rtx_hdr;
                run.info.effective_rtx_hdr = plan.effective_rtx_hdr;
                run.info.runtime_confirmed = runtime_confirmed;
                run.info.native_brightness_supported = brightness_supported;
                run.info.requested_native_brightness_offset = next_brightness_offset;
                run.info.effective_native_brightness_offset = brightness_effective.then_some(next_brightness_offset);
                run.lut_cube_path = plan.lut_cube_path;
                run.info.effective_hwdec = plan.effective_hwdec.clone();
                run.info.deband = next_deband;
                run.info.lut = next_lut;
                run.info.audio_dsp = next_audio_dsp;
                run.info.active_shaders = plan.active_shaders;
                run.info.backend = plan.backend;
                run.info.warnings = plan_warnings.clone();
                run.clean_letterbox = next_lb;
                run.letterbox_top = next_lb_top;
                run.letterbox_bottom = next_lb_bot;
                run.split_compare = next_split;
                run.alpha_purify = next_alpha_purify;
                run.erase_enabled = next_erase_enabled;
                run.erase_boxes = next_erase_boxes;
                Some(run.info.clone())
            } else {
                None
            }
        } else {
            None
        };

        Ok(json!({
            "applied": updated.is_some(),
            "running": updated.is_some(),
            "needs_relaunch": false,
            "session": updated,
        }))
    }

    /// Best-effort live playback & track state snapshot from mpv IPC.
    /// Never panics if mpv is starting up or IPC is temporarily busy.
    /// Match the current verified-token media, without exposing the token/path.
    pub fn purify_compat_owns_source(&self,expected:&str,source:&str)->bool{
        let Ok(_op)=self.configuration_lock.try_lock() else{return false;};
        let Ok(mut g)=self.inner.lock() else{return false;};let Some(run)=g.as_mut() else{return false;};
        run.info.session_id==expected&&run.current_source==source&&run.info.embedded&&run.info.wid.is_some_and(video_host_active)&&matches!(run.child.try_wait(),Ok(None))
    }
    pub fn live_state(&self) -> Value {
        // A busy lifecycle is unknown, not a stopped player or a new session's sample.
        let Ok(_operation) = self.configuration_lock.try_lock() else {
            // Keep the last confirmed frontend state while heavy reconfiguration
            // owns the lifecycle lock. Do not attach unrelated session data.
            if self.reconfiguring.load(Ordering::Acquire) {
                let info=self.inner.lock().ok().and_then(|g|g.as_ref().map(|r|r.info.clone()));
                if let Some(info)=info.filter(|i|i.wid.is_some_and(video_host_active)) {
                    return json!({"busy":true,"render_reconfig_pending":true,"session":info});
                }
            }
            return json!({"busy":true});
        };
        let (mut session_info, has_cube, probe_due,verified_vs,authorized_source) = {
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
            let now=std::time::Instant::now();
            let due=run.info.observed_super_res.is_none() && run.last_render_probe.is_none_or(|at|now.duration_since(at)>=std::time::Duration::from_secs(2));
            if due {run.last_render_probe=Some(now);}
            (run.info.clone(),run.lut_cube_path.is_some(),due,run.verified_vs.clone(),run.current_source.clone())
        };

        if self.reconfiguring.load(Ordering::Acquire) {
            return json!({"running":true,"render_reconfig_pending":true,"session":session_info});
        }
        let mut props = query_mpv_properties(&[
            "time-pos",
            "duration",
            "pause",
            "speed",
            "volume",
            "mute",
            "eof-reached",
            "core-idle",
            "paused-for-cache",
            "vo-configured",
            "options/keepaspect",
            "options/panscan",
            "fullscreen",
            "video-params/w",
            "video-params/h",
            "video-out-params/w",
            "video-out-params/h",
            "osd-dimensions",
            "estimated-vf-fps",
            "path","container-fps","video-format","video-dec-params","video-params","video-out-params",
            "hwdec-current",
            "hwdec-interop", "video-codec", "video-bitrate",
            "decoder-frame-drop-count", "frame-drop-count",
            "vf",
            "glsl-shaders",
            "aid",
            "sid",
            "track-list",
            "current-vo",
            "options/gpu-api",
            "options/scale",
            "options/scale-antiring",
            "brightness",
        ]);

        // The original typed video parameter objects are the source of these
        // duplicate color fields. Avoid extra IPC requests during every poll.
        for root in ["video-params", "video-out-params"] {
            for field in ["primaries", "gamma"] {
                if let Some(value) = props.get(root).and_then(|v| v.get(field)).filter(|v| !v.is_null()).cloned() {
                    props.insert(format!("{root}/{field}"), value);
                }
            }
        }

        let supported = !session_info.rtx_hdr && native_brightness_supported(&props);
        let wanted = session_info.requested_native_brightness_offset;
        let target = native_brightness_baseline(&session_info.lut, has_cube) + wanted;
        let effective = if supported && props.get("brightness").and_then(Value::as_f64)
            .is_some_and(|v| (v - f64::from(target)).abs() < 0.01) { Some(wanted) } else { None };
        session_info.native_brightness_supported = supported;
        session_info.effective_native_brightness_offset = effective;
        let aspect_mode = observed_aspect_mode(&props);
        session_info.effective_aspect_mode = aspect_mode;
        let mut verified_vs_current=true;
        if let Some(b)=&verified_vs{
            let sample=query_mpv_properties(b.output_keys());
            if !b.valid(&sample)||(b.temporal()&&vs_output::pts(&sample).is_none()) {
                verified_vs_current=false;session_info.runtime_confirmed=false;
                if b.spatial(){session_info.observed_super_res=None;}
                session_info.observed_interp=None;session_info.observed_generated_fps=None;
            }
        }
        if verified_vs.is_none() && probe_due && session_info.observed_super_res.is_none() && props.get("vo-configured").and_then(Value::as_bool)==Some(true) {
            let mut ev=props.clone();
            ev.extend(query_mpv_properties(&["vo-passes", "glsl-shader-opts"]));
            let observed=observed_native_sr(&session_info.effective_super_res,&ev);
            let strength=if observed.is_some() && native_sr_strength_option(&session_info.effective_super_res,session_info.requested_sr_strength)
                .is_some_and(|expected|shader_option_confirmed(&expected,ev.get("glsl-shader-opts"))) { Some(session_info.requested_sr_strength) } else {None};
            session_info.observed_super_res=observed.clone();session_info.effective_sr_strength=strength;
            if let Ok(mut g)=self.inner.lock() { if let Some(run)=g.as_mut() {
                if run.info.session_id==session_info.session_id {
                    run.info.observed_super_res=observed;run.info.effective_sr_strength=strength;
                }
            }}
        }
        let tracks = props
            .get("track-list")
            .filter(|v| v.is_array())
            .cloned()
            .unwrap_or_else(|| json!([]));
        let osd_dimensions = props
            .get("osd-dimensions")
            .and_then(parse_osd_dimensions)
            .map(|d| json!(d))
            .unwrap_or(Value::Null);

        // An immediate host teardown can cancel the process while IPC was active.
        // Never publish the resulting stale clock or track list.
        if self.current_public_session(&session_info.session_id).is_err(){return json!({"running":false});}
        let purify_compat_audio=if session_info.effective_super_res=="off"&&session_info.effective_interp=="off"&&!session_info.effective_rtx_hdr&&!session_info.rtx_hdr&&!session_info.deband&&session_info.lut=="none"&&session_info.audio_dsp=="native"&&session_info.requested_native_brightness_offset==0&&session_info.effective_native_brightness_offset==Some(0){
            purify_compat_original_signal(&props,&authorized_source)
        }else{None};
        let decoder = observed_decoder_receipt(&props, &session_info.session_id, &authorized_source, &session_info.hwdec_mode, &session_info.effective_hwdec);
        let runtime = json!({
                "purify_compat_source_verified":purify_compat_audio.is_some(),
                "purify_compat_audio_tracks":purify_compat_audio,
                "observed_super_res": session_info.observed_super_res.clone(),
                "observed_interp": session_info.observed_interp.clone(),
                "generated_media_fps":session_info.observed_generated_fps,
                "r73_spatial_source_verified":vs_output::manual_source_ready(&props,&authorized_source),
            "art_relaunch_source_verified":vs_output::art_relaunch_signal(&props,&authorized_source).is_some(),
                "presentation_fps":Value::Null,
                "confirmed": verified_vs_current && props.contains_key("hwdec-current") && props.contains_key("vf"),
                "gpu_api_option": props.get("options/gpu-api").cloned().unwrap_or(Value::Null),
                "scale_filter": props.get("options/scale").cloned().unwrap_or(Value::Null),
                "scale_antiring": props.get("options/scale-antiring").cloned().unwrap_or(Value::Null),
                "current_vo": props.get("current-vo").cloned().unwrap_or(Value::Null),
                "hwdec_current": props.get("hwdec-current").cloned().unwrap_or(Value::Null),
                "decoder_observation": decoder.clone(),
                "video_codec": decoder.get("video_codec").cloned().unwrap_or(Value::Null),
                "active_vf": props.get("vf").cloned().unwrap_or(Value::Null),
                "active_shaders": props.get("glsl-shaders").cloned().unwrap_or(Value::Null),
                "video_out_w": props.get("video-out-params/w").cloned().unwrap_or(Value::Null),
                "video_out_h": props.get("video-out-params/h").cloned().unwrap_or(Value::Null),
                "estimated_vf_fps": props.get("estimated-vf-fps").cloned().unwrap_or(Value::Null),
                "source_primaries": props.get("video-params/primaries").cloned().unwrap_or(Value::Null),
                "source_transfer": props.get("video-params/gamma").cloned().unwrap_or(Value::Null),
                "output_primaries": props.get("video-out-params/primaries").cloned().unwrap_or(Value::Null),
                "output_transfer": props.get("video-out-params/gamma").cloned().unwrap_or(Value::Null),
        });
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
            "paused_for_cache": props.get("paused-for-cache").cloned().unwrap_or(Value::Null),
            "vo_configured": props.get("vo-configured").cloned().unwrap_or(Value::Null),
            "aspect_mode": aspect_mode,
            "native_brightness_supported": supported,
            "requested_native_brightness_offset": wanted,
            "effective_native_brightness_offset": effective,
            "video_w": props.get("video-params/w").cloned().unwrap_or(Value::Null),
            "video_h": props.get("video-params/h").cloned().unwrap_or(Value::Null),
            "video_out_w": props.get("video-out-params/w").cloned().unwrap_or(Value::Null),
            "video_out_h": props.get("video-out-params/h").cloned().unwrap_or(Value::Null),
            "osd_dimensions": osd_dimensions,
            "fps": props.get("estimated-vf-fps").cloned().unwrap_or(Value::Null),
            "hwdec_current": props.get("hwdec-current").cloned().unwrap_or(Value::Null),
            "decoder_observation": decoder,
            "active_vf": props.get("vf").cloned().unwrap_or(Value::Null),
            "active_shaders": props.get("glsl-shaders").cloned().unwrap_or(Value::Null),
            "aid": props.get("aid").cloned().unwrap_or(Value::Null),
            "sid": props.get("sid").cloned().unwrap_or(Value::Null),
            "tracks": tracks,
            "runtime": runtime,
        })
    }
}


fn observed_decoder_receipt(
    props: &std::collections::HashMap<String, Value>,
    session_id: &str,
    authorized_source: &str,
    requested: &str,
    planned: &str,
) -> Value {
    fn text(v: Option<&Value>) -> Option<&str> {
        v.and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty() && s.len() <= 160)
    }
    fn positive(v: Option<&Value>) -> Option<u64> {
        v.and_then(Value::as_u64).filter(|n| *n > 0)
    }
    fn count(v: Option<&Value>) -> Option<u64> { v.and_then(Value::as_u64) }
    fn metric(v: Option<&Value>) -> Option<f64> {
        v.and_then(Value::as_f64).filter(|n| n.is_finite() && *n >= 0.0)
    }
    // Nominal decoded *surface* format, not encoded stream bit depth/profile.
    fn surface_bits(fmt: Option<&str>) -> Option<u8> {
        let fmt = fmt?.to_ascii_lowercase();
        match fmt.as_str() {
            "nv12" | "nv21" | "yuv420p" | "yuv422p" | "yuv444p" | "yuvj420p" | "yuyv422" |
            "rgb24" | "rgba" | "bgra" | "bgr0" => Some(8),
            "p010" | "p010le" | "p010be" | "yuv420p10" | "yuv420p10le" | "yuv420p10be" |
            "yuv422p10le" | "yuv422p10be" | "yuv444p10le" | "yuv444p10be" => Some(10),
            "p012" | "p012le" | "p012be" | "yuv420p12le" | "yuv420p12be" |
            "yuv422p12le" | "yuv422p12be" | "yuv444p12le" | "yuv444p12be" => Some(12),
            // P016 storage may also carry a lower-precision coded stream: do not
            // claim coded bit depth from a 16-bit container.
            "p016" | "p016le" | "p016be" | "yuv420p16le" | "yuv420p16be" |
            "yuv422p16le" | "yuv422p16be" | "yuv444p16le" | "yuv444p16be" => Some(16),
            _ => None,
        }
    }
    let dec = props.get("video-dec-params");
    let get_dec = |key: &str| dec.and_then(|v| v.get(key));
    let width = positive(get_dec("w")).filter(|n| *n<=16384);
    let height = positive(get_dec("h")).filter(|n| *n<=16384);
    let vo = props.get("vo-configured").and_then(Value::as_bool);
    let raw = text(props.get("hwdec-current"));
    let source_verified = !authorized_source.is_empty()&&props.get("path").and_then(Value::as_str)==Some(authorized_source);
    let named_hw = raw.is_some_and(|s| matches!(s,
        "d3d11va" | "d3d11va-copy" | "dxva2" | "dxva2-copy" | "nvdec" | "nvdec-copy" |
        "cuda" | "cuda-copy" | "vaapi" | "vaapi-copy" | "vdpau" | "vdpau-copy" |
        "videotoolbox" | "videotoolbox-copy" | "mediacodec" | "mediacodec-copy" |
        "vulkan" | "vulkan-copy" | "qsv" | "qsv-copy" | "drm" | "drm-copy" | "mmal" | "mmal-copy"));
    let tracks = props.get("track-list").and_then(Value::as_array);
    let videos=tracks.map(|t|t.iter().filter(|x| x.get("type").and_then(Value::as_str)==Some("video")&&x.get("selected").and_then(Value::as_bool)==Some(true)).collect::<Vec<_>>()).unwrap_or_default();
    let video=if videos.len()==1&&videos[0].get("id").and_then(Value::as_i64).is_some_and(|n|n>0){Some(videos[0])}else{None};
    let audio=tracks.and_then(|t|t.iter().find(|x|x.get("type").and_then(Value::as_str)==Some("audio")&&x.get("selected").and_then(Value::as_bool)==Some(true)));
    let format_codec=text(props.get("video-format"));
    let selected_codec=text(video.and_then(|v|v.get("codec")));
    let codec_consistent=match(format_codec, selected_codec){(Some(a),Some(b))=>a.eq_ignore_ascii_case(b),_=>true};
    let codec=if codec_consistent{format_codec.or(selected_codec)}else{None};
    let typed=source_verified&&vo==Some(true)&&props.get("current-vo").and_then(Value::as_str)==Some("gpu-next")&&
        width.is_some()&&height.is_some()&&video.is_some()&&codec.is_some()&&metric(props.get("time-pos")).is_some();
    let kind=if typed&&raw==Some("no"){"software"}else if typed&&named_hw{"hardware"}else{"unknown"};
    let transfer=if kind!="hardware"{None}else if raw.is_some_and(|s|s.ends_with("-copy")){Some("cpu_copy")}else{Some("hardware_surface_copy_unverified")};
    let pix=text(get_dec("pixelformat"));
    let hw_pix=text(get_dec("hw-pixelformat"));
    json!({
        "session_id": session_id,
        "status": kind, "source_verified":source_verified,"decoder_metadata_observed":typed,"actual_decoder_ready": typed&&kind!="unknown",
        "requested_mode": requested, "planned_hwdec": planned,
        "hwdec_current": raw, "hwdec_interop": text(props.get("hwdec-interop")),
        "transfer_path": transfer, "video_codec": codec, "codec_metadata_consistent":codec_consistent,
        "video_codec_description": text(props.get("video-codec")),
        "codec_profile": text(get_dec("profile")).or_else(|| text(video.and_then(|v| v.get("codec-profile")))),
        "selected_video_track": video.and_then(|v| v.get("id")).and_then(Value::as_i64),
        "selected_audio_track": audio.and_then(|v| v.get("id")).and_then(Value::as_i64),
        "selected_audio_codec": text(audio.and_then(|v| v.get("codec"))),
        "decoder_w": width, "decoder_h": height,
        "decoder_pixelformat": pix, "hardware_surface_format": hw_pix,
        "nominal_surface_bit_depth": surface_bits(hw_pix.or(pix)),
        "decoder_primaries": text(get_dec("primaries")), "decoder_transfer": text(get_dec("gamma")),
        "decoder_color_matrix": text(get_dec("colormatrix")), "decoder_color_range":text(get_dec("colorlevels")).or_else(||text(get_dec("levels"))),
        "resolved_video_transfer":text(props.get("video-params/gamma")), "resolved_video_primaries":text(props.get("video-params/primaries")),
        "output_transfer":text(props.get("video-out-params/gamma")), "output_primaries":text(props.get("video-out-params/primaries")),
        "video_bitrate_bps_estimate": metric(props.get("video-bitrate")).filter(|n|*n>0.0),
        "container_fps": metric(props.get("container-fps")).filter(|n|*n>0.0),
        "filtered_fps_estimate": metric(props.get("estimated-vf-fps")).filter(|n|*n>0.0),
        "output_w": positive(props.get("video-out-params/w")), "output_h": positive(props.get("video-out-params/h")),
        "decoder_dropped_frames": count(props.get("decoder-frame-drop-count")),
        "output_dropped_frames": count(props.get("frame-drop-count")),
        "vo_configured": vo, "time_pos": metric(props.get("time-pos")),
        "paused": props.get("pause").and_then(Value::as_bool),
        "paused_for_cache": props.get("paused-for-cache").and_then(Value::as_bool),
    })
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

struct RenderReconfigGuard<'a>(&'a AtomicBool);
impl Drop for RenderReconfigGuard<'_> {
    fn drop(&mut self) { self.0.store(false,Ordering::Release); }
}
fn normalized_sr_strength(v:f64)->f64 { if v.is_finite(){v.clamp(0.5,1.5)}else{1.0} }
fn native_sr_strength_option(mode:&str,v:f64)->Option<String>{
    let s=normalized_sr_strength(v);
    match mode {
        "fsr_easu"=>Some(format!("FSR/fsr_strength={s:.3}")),
        "cas_light"=>Some(format!("cas/sharpness={:.3}",(0.65*s).clamp(0.0,1.0))),
        _=>None, // RTX driver's intensity and trained neural models are not this slider.
    }
}
fn shader_option_confirmed(expected:&str,observed:Option<&Value>)->bool{
    let Some((key,wanted))=expected.split_once('=') else{return false};
    let Ok(wanted)=wanted.parse::<f64>() else{return false};
    fn same_num(v:&Value,wanted:f64)->bool{
        v.as_f64().or_else(||v.as_str()?.parse().ok()).is_some_and(|n|(n-wanted).abs()<0.002)
    }
    match observed{
        Some(Value::Object(m))=>m.get(key).is_some_and(|v|same_num(v,wanted)),
        Some(Value::String(s))=>s.split(',').filter_map(|p|p.split_once('=')).any(|(k,v)|k==key&&v.parse::<f64>().ok().is_some_and(|n|(n-wanted).abs()<0.002)),
        Some(Value::Array(a))=>a.iter().any(|v|match v{
            Value::Object(m)=>m.get("key").or_else(||m.get("name")).and_then(Value::as_str)==Some(key)&&m.get("value").is_some_and(|v|same_num(v,wanted)),
            Value::String(s)=>s.split_once('=').is_some_and(|(k,v)|k==key&&v.parse::<f64>().ok().is_some_and(|n|(n-wanted).abs()<0.002)),
            _=>false
        }),_=>false
    }
}
fn native_render_health_confirmed(p:&std::collections::HashMap<String,Value>)->bool {
    p.get("current-vo").and_then(Value::as_str) == Some("gpu-next")
        && p.get("vo-configured").and_then(Value::as_bool) == Some(true)
        && p.contains_key("vf") && p.contains_key("hwdec-current")
}
fn native_render_activation_confirmed(mode:&str,p:&std::collections::HashMap<String,Value>,strength:f64,check_strength:bool)->bool {
    if !native_render_health_confirmed(p) {return false;}
    let known = matches!(mode,"off" | "fsr_easu" | "cas_light" | "art_cnn_c4_f16" | "art_cnn_c4_f32" | "anime4k_small" | "anime4k_medium" | "anime4k_large" | "rtx_vsr");
    if known && observed_native_sr(mode,p).is_none(){return false;}
    if check_strength {
        if let Some(expected)=native_sr_strength_option(mode,strength) {
            if !shader_option_confirmed(&expected,p.get("glsl-shader-opts")){return false;}
        }
    }
    true
}
fn observed_native_sr(mode:&str,p:&std::collections::HashMap<String,Value>)->Option<String>{
    if p.get("current-vo").and_then(Value::as_str)!=Some("gpu-next") || p.get("vo-configured").and_then(Value::as_bool)!=Some(true){return None}
    let fresh=p.get("vo-passes").and_then(|v|v.get("fresh")).and_then(Value::as_array);
    let paths=p.get("glsl-shaders").and_then(Value::as_array);
    let pass=|name:&str|fresh.is_some_and(|a|a.iter().any(|v|v.get("desc").and_then(Value::as_str).is_some_and(|d|d.contains(name))));
    let shader=|name:&str|paths.is_some_and(|a|a.iter().any(|v|v.as_str().is_some_and(|s|Path::new(s).file_name().and_then(|x|x.to_str())==Some(name))));
    let anime_guard_confirmed=pass("Biro Anime source-reference")&&pass("Biro Anime symmetric source-envelope");
    let confirmed=match mode {
        "off"=>true,
        "fsr_easu"=>shader("FSR.glsl")&&pass("Biro FSR EASU"),
        "cas_light"=>shader("cas.glsl")&&pass("Biro CAS linear source-reference")&&pass("Biro CAS linear contrast-adaptive bounded sharpening"),
        "art_cnn_c4_f16"=>shader("ArtCNN_C4F16.glsl")&&pass("ArtCNN C4F16"),
        "art_cnn_c4_f32"=>shader("ArtCNN_C4F32.glsl")&&pass("ArtCNN C4F32"),
        "anime4k_small"=>shader("Biro_Anime4K_S_Guarded.glsl")&&pass("Restore-CNN-(S)")&&anime_guard_confirmed,
        "anime4k_medium"=>shader("Biro_Anime4K_M_Guarded.glsl")&&pass("Restore-CNN-(M)")&&anime_guard_confirmed,
        "anime4k_large"=>shader("Biro_Anime4K_L_Guarded.glsl")&&pass("Restore-CNN-(L)")&&anime_guard_confirmed,
        // Driver/path evidence, not proof of an NVIDIA neural network or model identity.
        "rtx_vsr"=>{
            let vf=p.get("vf").cloned().unwrap_or(Value::Null).to_string();
            let doubled=p.get("video-params/w").and_then(Value::as_u64).zip(p.get("video-out-params/w").and_then(Value::as_u64)).is_some_and(|(a,b)|a>0&&b==a*2);
            if vf.contains("d3d11vpp")&&vf.contains("nvidia")&&doubled{return Some("rtx_vsr_d3d11vpp_2x".into());} false
        }
        _=>false,
    };
    confirmed.then(||mode.to_string())
}
fn prepare_native_shader_cache(root:&Path)->Option<PathBuf>{
    const MAX:u64=128*1024*1024;
    let canonical=root.canonicalize().ok()?;if !canonical.is_absolute(){return None}
    let mut dir=canonical.clone();
    for name in ["cache","biro-mpv-gpu-v1"]{
        dir.push(name);
        if !dir.exists(){std::fs::create_dir(&dir).ok()?;}
        let m=std::fs::symlink_metadata(&dir).ok()?;
        if !m.is_dir()||m.file_type().is_symlink(){return None}
        #[cfg(windows)]{
            use std::os::windows::fs::MetadataExt;
            if m.file_attributes()&0x400!=0{return None}
        }
        if !dir.canonicalize().ok()?.starts_with(&canonical){return None}
    }
    let mut total=0u64;let mut stack=vec![(dir.clone(),0u8)];let mut count=0u32;
    while let Some((p,depth))=stack.pop(){
        if depth>4{return None}
        for item in std::fs::read_dir(p).ok()? {
            let item=item.ok()?;let m=std::fs::symlink_metadata(item.path()).ok()?;count+=1;
            if count>4096||m.file_type().is_symlink(){return None}
            #[cfg(windows)]{use std::os::windows::fs::MetadataExt;if m.file_attributes()&0x400!=0{return None}}
            if m.is_dir(){stack.push((item.path(),depth+1));}else if m.is_file(){total=total.saturating_add(m.len());}else{return None}
            if total>=MAX{return None}
        }
    }
    Some(dir)
}

const NATIVE_BRIGHTNESS_PROPERTIES: &[&str] = &[
    "current-vo", "vo-configured", "video-params/gamma", "video-out-params/gamma", "brightness",
];
fn native_brightness_baseline(lut: &str, cube: bool) -> i32 {
    if cube { 0 } else { lut_eq_params(lut).3 }
}
fn native_brightness_supported(props: &std::collections::HashMap<String, Value>) -> bool {
    fn sdr(v: Option<&Value>) -> bool {
        matches!(v.and_then(Value::as_str), Some("bt.1886" | "bt.709" | "srgb" | "gamma2.2" | "gamma2.8" | "gamma22" | "gamma28"))
    }
    props.get("current-vo").and_then(Value::as_str) == Some("gpu-next")
        && props.get("vo-configured").and_then(Value::as_bool) == Some(true)
        && sdr(props.get("video-params/gamma")) && sdr(props.get("video-out-params/gamma"))
        && props.get("brightness").and_then(Value::as_f64).is_some()
}

fn allowed_public_command(command: &Value, origin: Option<&url::Origin>) -> bool {
    let Some(a) = command.as_array() else { return false; };
    let Some(name) = a.first().and_then(Value::as_str) else { return false; };
    match name {
        "set_property" if a.len() == 3 => match a[1].as_str() {
            Some("pause" | "mute") => a[2].is_boolean(),
            Some("speed") => a[2].as_f64().is_some_and(|v| (0.25..=4.0).contains(&v)),
            Some("volume") => a[2].as_f64().is_some_and(|v| (0.0..=100.0).contains(&v)),
            Some("aid" | "sid") => a[2].as_u64().is_some() || matches!(a[2].as_str(), Some("no" | "auto")),
            _ => false,
        },
        "seek" if a.len() == 3 => a[1].as_f64().is_some_and(f64::is_finite)
            && matches!(a[2].as_str(), Some("absolute" | "relative")),
        "sub-add" if a.len() == 4 => {
            let Some(u) = a[1].as_str().and_then(|s| url::Url::parse(s).ok()) else { return false; };
            let is_loopback = matches!(u.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
            let is_known_subtitle = u.path().strip_prefix("/api/subtitles/whisper/vtt/")
                .is_some_and(|id| !id.is_empty() && id.len() <= 128 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
            is_loopback && origin.is_some_and(|o| *o == u.origin()) && u.scheme() == "http"
                && u.username().is_empty() && u.password().is_none() && u.query().is_none()
                && u.fragment().is_none() && is_known_subtitle
                && a[2].as_str() == Some("select") && a[3].as_str().is_some_and(|title| title.len() <= 1024)
        }
        _ => false,
    }
}

fn track_number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse::<u64>().ok()).filter(|n| *n > 0)
}

fn valid_current_track_request(tracks: Option<&Value>, kind: &str, wanted: &Value) -> bool {
    let Some(list) = tracks.and_then(Value::as_array) else { return false; };
    if matches!(wanted.as_str(), Some("no" | "auto")) { return true; }
    track_number(wanted).is_some_and(|n| list.iter().any(|t| t.get("type").and_then(Value::as_str) == Some(kind)
        && t.get("id").and_then(track_number) == Some(n)))
}

fn confirmed_current_track(tracks: Option<&Value>, kind: &str, wanted: &Value, observed: Option<&Value>) -> Option<Value> {
    let list = tracks?.as_array()?;
    let mut selected = list.iter().filter(|t| t.get("type").and_then(Value::as_str) == Some(kind)
        && t.get("selected").and_then(Value::as_bool) == Some(true));
    let selected_id = selected.next().and_then(|t| t.get("id").and_then(track_number));
    if selected.next().is_some() { return None; }
    let actual = observed?;
    if actual.as_str() == Some("no") && selected_id.is_none()
        && matches!(wanted.as_str(), Some("no" | "auto")) { return Some(json!("no")); }
    let id = track_number(actual)?;
    if selected_id != Some(id) || (wanted.as_str() != Some("auto") && track_number(wanted) != Some(id)) { return None; }
    Some(json!(id))
}

fn query_mpv_properties(props: &[&str]) -> std::collections::HashMap<String, Value> {
    ipc::properties(props)
}

fn send_mpv_ipc_json(payload: &Value) -> Result<Value, String> {
    let command = payload.get("command").cloned().ok_or_else(|| "mpv IPC 缺少 command".to_string())?;
    ipc::command(command)
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn decoder_receipt_never_promotes_request_or_unknown() {
        use std::collections::HashMap;
        let mut p=HashMap::new();
        let mk=|p:&HashMap<String,Value>|observed_decoder_receipt(p,"current","http://local/source","d3d11","d3d11va");
        assert_eq!(mk(&p)["status"],"unknown");
        p.insert("hwdec-current".into(),json!("d3d11va"));
        assert_eq!(mk(&p)["status"],"unknown");
        p.insert("vo-configured".into(),json!(true));
        p.insert("current-vo".into(),json!("gpu-next"));p.insert("path".into(),json!("http://local/source"));p.insert("time-pos".into(),json!(0));
        p.insert("track-list".into(),json!([{"type":"video","selected":true,"id":1,"codec":"hevc"}]));
        p.insert("video-dec-params".into(),json!({"w":3840,"h":2160,"pixelformat":"d3d11","hw-pixelformat":"p010","gamma":"pq","primaries":"bt.2020"}));
        p.insert("video-format".into(),json!("hevc"));
        p.insert("decoder-frame-drop-count".into(),json!(0));
        p.insert("frame-drop-count".into(),json!(3));
        let hard=mk(&p);
        assert_eq!(hard["status"],"hardware");assert_eq!(hard["nominal_surface_bit_depth"],10);
        assert_eq!(hard["decoder_w"],3840);assert_eq!(hard["decoder_transfer"],"pq");
        p.insert("path".into(),json!("http://local/wrong"));assert_eq!(mk(&p)["status"],"unknown");p.insert("path".into(),json!("http://local/source"));
        p.insert("track-list".into(),json!([{"type":"video","selected":true,"id":1},{"type":"video","selected":true,"id":2}]));assert_eq!(mk(&p)["status"],"unknown");p.insert("track-list".into(),json!([{"type":"video","selected":true,"id":1,"codec":"hevc"}]));
        assert_eq!(hard["output_dropped_frames"],3);assert_eq!(hard["decoder_dropped_frames"],0);
        assert_eq!(hard["transfer_path"],"hardware_surface_copy_unverified");
        assert!(hard["codec_profile"].is_null());
        p.insert("video-format".into(),json!("h264"));assert_eq!(mk(&p)["status"],"unknown");assert_eq!(mk(&p)["codec_metadata_consistent"],false);p.insert("video-format".into(),json!("hevc"));
        p.insert("hwdec-current".into(),json!("d3d11va-copy"));assert_eq!(mk(&p)["transfer_path"],"cpu_copy");
        p.insert("hwdec-current".into(),json!("no"));assert_eq!(mk(&p)["status"],"software");
        p.insert("hwdec-current".into(),json!("auto"));assert_eq!(mk(&p)["status"],"unknown");
        p.remove("hwdec-current");assert_eq!(mk(&p)["status"],"unknown");
        p.insert("hwdec-current".into(),json!("d3d11va"));p.insert("vo-configured".into(),json!(false));
        assert_eq!(mk(&p)["status"],"unknown");
    }

    #[test]
    fn cas_native_evidence_requires_both_linear_r2_passes() {
        let mut p=std::collections::HashMap::from([
            ("current-vo".to_string(),json!("gpu-next")),
            ("vo-configured".to_string(),json!(true)),
            ("glsl-shaders".to_string(),json!(["cas.glsl"])),
            ("vo-passes".to_string(),json!({"fresh":[{"desc":"Biro CAS linear contrast-adaptive bounded sharpening"}]})),
        ]);
        assert_eq!(observed_native_sr("cas_light",&p),None);
        p.insert("vo-passes".into(),json!({"fresh":[{"desc":"Biro CAS"}]}));
        assert_eq!(observed_native_sr("cas_light",&p),None);
        p.insert("vo-passes".into(),json!({"fresh":[{"desc":"Biro CAS linear source-reference"},{"desc":"Biro CAS linear contrast-adaptive bounded sharpening"}]}));
        assert_eq!(observed_native_sr("cas_light",&p).as_deref(),Some("cas_light"));
    }

    #[test]
    fn anime_native_evidence_requires_both_biro_source_guard_passes() {
        let mut p=std::collections::HashMap::from([
            ("current-vo".to_string(),json!("gpu-next")),
            ("vo-configured".to_string(),json!(true)),
            ("glsl-shaders".to_string(),json!(["Biro_Anime4K_S_Guarded.glsl"])),
            ("vo-passes".to_string(),json!({"fresh":[{"desc":"Anime4K-v4.0-Restore-CNN-(S)"}]})),
        ]);
        assert_eq!(observed_native_sr("anime4k_small",&p),None);
        p.insert("vo-passes".into(),json!({"fresh":[{"desc":"Anime4K-v4.0-Restore-CNN-(S)"},{"desc":"Biro Anime source-reference"},{"desc":"Biro Anime symmetric source-envelope"}]}));
        assert_eq!(observed_native_sr("anime4k_small",&p).as_deref(),Some("anime4k_small"));
        assert_eq!(observed_native_sr("anime4k_medium",&p),None);
    }

    #[test]
    fn render_ack_without_health_or_exact_pass_is_not_activation() {
        use std::collections::HashMap;
        let mut props = HashMap::new();
        assert!(!native_render_activation_confirmed("art_cnn_c4_f16",&props,1.,false));
        props.insert("current-vo".into(),json!("gpu-next"));
        props.insert("vo-configured".into(),json!(true));
        props.insert("vf".into(),json!([]));
        props.insert("hwdec-current".into(),json!("d3d11va"));
        props.insert("glsl-shaders".into(),json!(["ArtCNN_C4F16.glsl"]));
        assert!(!native_render_activation_confirmed("art_cnn_c4_f16",&props,1.,false));
        props.insert("vo-passes".into(),json!({"fresh":[{"desc":"ArtCNN C4F32"}]}));
        assert!(!native_render_activation_confirmed("art_cnn_c4_f16",&props,1.,false));
        props.insert("vo-passes".into(),json!({"fresh":[{"desc":"ArtCNN C4F16"}]}));
        assert!(native_render_activation_confirmed("art_cnn_c4_f16",&props,1.,false));
        assert!(!native_render_activation_confirmed("art_cnn_c4_f32",&props,1.,false));
        props.insert("glsl-shaders".into(),json!(["FSR.glsl"]));
        props.insert("vo-passes".into(),json!({"fresh":[{"desc":"Biro FSR EASU"}]}));
        props.insert("glsl-shader-opts".into(),json!({"FSR/fsr_strength":0.5}));
        assert!(native_render_activation_confirmed("fsr_easu",&props,0.5,true));
        assert!(!native_render_activation_confirmed("fsr_easu",&props,1.5,true));
        assert!(native_render_activation_confirmed("off",&props,1.,false));
    }

    fn mk_req(sr: &str, interp: &str, rtx_hdr: bool) -> NativeLaunchReq {
        NativeLaunchReq {
            art_relaunch:None,source_size_hint:None,
            art_manual_animation:false,span_manual_animation:false,
            stream_url: "http://127.0.0.1:8789/test.m3u8".into(),
            title: "Test".into(),
            start_sec: 0.0,
            aspect_mode: AspectMode::Contain,
            super_res: sr.into(),
            sr_strength:1.0,
            interp: interp.into(),
            rtx_hdr,
            hwdec_mode: "auto".into(),
            wid: Some(1234),
            speed: None,
            volume: None,
            muted: false,
            deband: false,
            lut: String::new(),
            clean_letterbox: false,
            letterbox_top: None,
            letterbox_bottom: None,
            alpha_purify: None,
            erase_enabled: false,
            erase_boxes: Vec::new(),
            split_compare: None,
            audio_dsp: String::new(),
            vs_backend: "auto".into(),
        }
    }

    #[test]
    fn public_native_tracks_require_current_type_and_actual_readback() {
        let tracks = json!([{ "id": 1, "type": "audio", "selected": true },
                            { "id": 2, "type": "audio", "selected": false },
                            { "id": 7, "type": "sub", "selected": false }]);
        assert!(valid_current_track_request(Some(&tracks),"audio",&json!(2)));
        assert!(!valid_current_track_request(Some(&tracks),"audio",&json!(7)));
        assert!(!valid_current_track_request(Some(&tracks),"audio",&json!(0)));
        assert!(!valid_current_track_request(None,"sub",&json!("no")));
        assert_eq!(confirmed_current_track(Some(&tracks),"audio",&json!(1),Some(&json!("1"))),Some(json!(1)));
        assert_eq!(confirmed_current_track(Some(&tracks),"audio",&json!(2),Some(&json!(2))),None);
        assert_eq!(confirmed_current_track(Some(&tracks),"audio",&json!("auto"),Some(&json!(1))),Some(json!(1)));
        assert_eq!(confirmed_current_track(Some(&tracks),"sub",&json!("no"),Some(&json!("no"))),Some(json!("no")));
        assert_eq!(confirmed_current_track(Some(&tracks),"audio",&json!("no"),Some(&json!("no"))),None);
        assert_eq!(confirmed_current_track(Some(&tracks),"sub",&json!("no"),None),None);
        let ctrl = NativeMpvController::new();
        assert!(ctrl.send_command(json!(["set_property","pause",true]), "missing").is_err());
        assert!(ctrl.stop_confirmed_session("").is_err());
    }

    #[test]
    fn rife_heavy_is_exact_distinct_model_not_lite_alias(){
        let shaders=std::env::temp_dir().join("biro-synthetic-plan-only-shaders");
        let heavy=shaders.join("rife_v4_26_heavy.vpy");
        let env=NativeLaunchEnv{shaders_dir:&shaders,cache_root:None,vapoursynth_dir:Some(&shaders),rife_vpy:None,rife_heavy_vpy:Some(&heavy),l4_span_vpy:None,l4_realesrgan_vpy:None,artcnn_dml_vpy:None,l4_animejanai_vpy:None,tensorrt_ready:false,tensorrt_plugins_dir:None,vram_mb:5994,is_discrete_gpu:true};
        let plan=resolve_native_launch_plan(&env,&mk_req("off","rife_v4_26_heavy",false)).unwrap();
        assert_eq!(plan.effective_interp,"rife_v4_26_heavy");
        assert!(plan.vf_entries.iter().any(|e|e.contains("rife_v4_26_heavy.vpy")));
        let lite=resolve_native_launch_plan(&env,&mk_req("off","rife_lite_half_scale",false)).unwrap();
        assert_eq!(lite.effective_interp,"display_resample");
        assert!(!lite.vf_entries.iter().any(|e|e.contains("rife_v4_26_heavy.vpy")));
        let low=NativeLaunchEnv{vram_mb:4096,..env};
        let plan=resolve_native_launch_plan(&low,&mk_req("off","rife_v4_26_heavy",false)).unwrap();
        assert_eq!(plan.effective_interp,"display_resample");
        assert!(!plan.uses_vapoursynth);
    }
    #[test]
    fn apisr_model_key_and_runtime_choice_are_independent() {
        let shaders = temp_shaders_dir();
        let span = shaders.join("sr_l4_span.vpy");
        let apisr = shaders.join("sr_l4_realesrgan.vpy");
        let mut env = NativeLaunchEnv {
            shaders_dir: &shaders, cache_root:None, vapoursynth_dir: Some(&shaders), rife_vpy: None, rife_heavy_vpy: None,
            l4_span_vpy: Some(&span), l4_realesrgan_vpy: None, artcnn_dml_vpy:None,l4_animejanai_vpy:None,
            tensorrt_ready: false, tensorrt_plugins_dir: None, vram_mb: 5994, is_discrete_gpu: true,
        };
        let missing = resolve_native_launch_plan(&env, &mk_req("real_esrgan_onnx", "off", false)).unwrap();
        assert_eq!(missing.effective_super_res, "off");
        assert_eq!(missing.tier, "off");
        assert!(missing.active_shaders.is_empty());
        assert!(!missing.vf_entries.iter().any(|f| f.contains("sr_l4_span")));
        assert!(!missing.warnings.is_empty());
        env.l4_realesrgan_vpy = Some(&apisr);
        let selected = resolve_native_launch_plan(&env, &mk_req("real_esrgan_onnx", "off", false)).unwrap();
        assert_eq!(selected.effective_super_res, "real_esrgan_onnx");
        assert!(selected.vf_entries.iter().any(|f| f.contains("sr_l4_realesrgan.vpy")));
        assert!(!selected.vf_entries.iter().any(|f| f.contains("sr_l4_span")));
        let alias = resolve_native_launch_plan(&env, &mk_req("apisr_onnx", "rife_lite_half_scale", false)).unwrap();
        assert_eq!(alias.effective_super_res, "real_esrgan_onnx");
        assert_eq!(alias.effective_interp, "display_resample");
        assert!(alias.args.iter().any(|a| a == "--no-config"));
        assert!(alias.args.iter().any(|a| a == "--load-scripts=no"));
        assert!(alias.args.iter().any(|a| a == "--ytdl=no"));
    }

    #[test]
    fn native_brightness_is_sdr_equality_not_display_gain() {
        let mut props = std::collections::HashMap::from([
            ("current-vo".into(), json!("gpu-next")), ("vo-configured".into(), json!(true)),
            ("video-params/gamma".into(), json!("bt.1886")), ("video-out-params/gamma".into(), json!("srgb")),
            ("brightness".into(), json!(0))
        ]);
        assert!(native_brightness_supported(&props));
        assert_eq!(native_brightness_baseline("cinema_vivid", false), 2);
        assert_eq!(native_brightness_baseline("cinema_vivid", true), 0);
        props.insert("video-out-params/gamma".into(), json!("pq"));
        assert!(!native_brightness_supported(&props));
        props.insert("video-out-params/gamma".into(), json!("unknown"));
        assert!(!native_brightness_supported(&props));
    }

    #[test]
    fn public_player_commands_only_support_application_controls() {
        let origin = url::Url::parse("http://127.0.0.1:8789/api/media/test").unwrap().origin();
        assert!(allowed_public_command(&json!(["set_property","pause",true]),Some(&origin)));
        assert!(allowed_public_command(&json!(["set_property","aid",1]),Some(&origin)));
        assert!(allowed_public_command(&json!(["seek",12.3,"absolute"]),Some(&origin)));
        assert!(allowed_public_command(&json!(["sub-add","http://127.0.0.1:8789/api/subtitles/whisper/vtt/job-1","select","本机字幕"]),Some(&origin)));
        assert!(!allowed_public_command(&json!(["set_property","unrelated-property","unused"]),Some(&origin)));
        assert!(!allowed_public_command(&json!(["set_property","volume",101]),Some(&origin)));
        assert!(!allowed_public_command(&json!(["sub-add","http://127.0.0.1:8790/api/subtitles/whisper/vtt/job-1","select","其他本机服务"]),Some(&origin)));
    }

    #[test]
    fn native_strength_and_render_observation_require_actual_contract() {
        assert_eq!(native_sr_strength_option("fsr_easu",1.25).as_deref(),Some("FSR/fsr_strength=1.250"));
        assert_eq!(native_sr_strength_option("cas_light",1.0).as_deref(),Some("cas/sharpness=0.650"));
        assert_eq!(native_sr_strength_option("art_cnn_c4_f16",1.2),None);
        assert!(shader_option_confirmed("FSR/fsr_strength=1.250",Some(&json!({"FSR/fsr_strength":"1.250"}))));
        assert!(!shader_option_confirmed("FSR/fsr_strength=1.250",Some(&json!({"FSR/fsr_strength":"1.000"}))));
        let mut p=std::collections::HashMap::from([
            ("current-vo".into(),json!("gpu-next")),("vo-configured".into(),json!(true)),
            ("glsl-shaders".into(),json!(["fixture/FSR.glsl"])),("vo-passes".into(),json!({"fresh":[{"desc":"lanczos"}]}))
        ]);
        assert_eq!(observed_native_sr("fsr_easu",&p),None);
        p.insert("vo-passes".into(),json!({"fresh":[{"desc":"Biro FSR EASU (12-tap)"}]}));
        assert_eq!(observed_native_sr("fsr_easu",&p).as_deref(),Some("fsr_easu"));
        assert_eq!(observed_native_sr("art_cnn_c4_f32",&p),None);
    }

    #[test]
    fn native_plan_refuses_absent_zero_and_negative_wid() {
        let shaders = temp_shaders_dir();
        let env = NativeLaunchEnv { shaders_dir:&shaders,cache_root:None, vapoursynth_dir:None,rife_vpy:None, rife_heavy_vpy: None,l4_span_vpy:None,l4_realesrgan_vpy:None,artcnn_dml_vpy:None,l4_animejanai_vpy:None,tensorrt_ready:false,tensorrt_plugins_dir:None,vram_mb:5994,is_discrete_gpu:true };
        for invalid in [None, Some(0), Some(-1), Some(i64::MAX)] {
            let mut req=mk_req("off","off",false);req.wid=invalid;
            assert!(resolve_native_launch_plan(&env,&req).is_err());
        }
        let plan=resolve_native_launch_plan(&env,&mk_req("off","off",false)).unwrap();
        assert!(plan.embedded && plan.args.iter().any(|a| a=="--wid=1234"));
        assert!(!plan.args.iter().any(|a| a=="--force-window=immediate" || a=="--osc=yes"));
        assert!(!register_video_host(0) && !activate_video_host(0) && !video_host_active(0));
    }

    #[test]
    fn aspect_mode_commands_and_observations_are_not_guesses() {
        let c = AspectMode::Contain; let z = AspectMode::Cover; let f = AspectMode::Fill;
        assert_eq!(c.launch_args()[0], "--keepaspect=yes");
        assert_eq!(z.launch_args()[1], "--panscan=1.0");
        assert_eq!(f.launch_args()[0], "--keepaspect=no");
        assert_eq!(f.commands()[0], json!(["set_property", "options/keepaspect", false]));
        assert_eq!(z.commands()[1], json!(["set_property", "options/panscan", 1.0]));
        let mut props = std::collections::HashMap::from([
            ("options/keepaspect".into(), json!(true)), ("options/panscan".into(), json!(1.0)),
            ("vo-configured".into(), json!(true)), ("fullscreen".into(), json!(false)),
        ]);
        assert_eq!(observed_aspect_mode(&props), Some(z));
        props.insert("options/panscan".into(), json!(0.0));
        assert_eq!(observed_aspect_mode(&props), Some(c));
        props.insert("options/keepaspect".into(), json!(false));
        assert_eq!(observed_aspect_mode(&props), Some(f));
        props.insert("fullscreen".into(), json!(true));
        assert_eq!(observed_aspect_mode(&props), None);
        props.insert("vo-configured".into(), json!(false));
        assert_eq!(observed_aspect_mode(&props), None);
        assert!(serde_json::from_str::<AspectMode>("\"stretch-all\"").is_err());
    }

    #[test]
    fn resolves_embedded_wid_mode_with_osd_disabled_and_lut_deband() {
        let shaders = temp_shaders_dir();
        let env = NativeLaunchEnv {
            shaders_dir: &shaders,
            cache_root:None, vapoursynth_dir: None,
            rife_vpy: None, rife_heavy_vpy: None,
            l4_span_vpy: None,
            l4_realesrgan_vpy: None,
            artcnn_dml_vpy:None,l4_animejanai_vpy:None,
            tensorrt_ready: false,
            tensorrt_plugins_dir: None,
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
            cache_root:None, vapoursynth_dir: None,
            rife_vpy: None, rife_heavy_vpy: None,
            l4_span_vpy: None,
            l4_realesrgan_vpy: None,
            artcnn_dml_vpy:None,l4_animejanai_vpy:None,
            tensorrt_ready: false,
            tensorrt_plugins_dir: None,
            vram_mb: 6144,
            is_discrete_gpu: true,
        };

        let mut sw_req = mk_req("rtx_vsr", "off", false);
        sw_req.hwdec_mode = "sw".into();
        let sw_plan = resolve_native_launch_plan(&env, &sw_req).unwrap();
        assert!(sw_plan.args.iter().any(|a| a == "--hwdec=no"));
        assert!(sw_plan.args.iter().any(|a| a == "--vd-lavc-threads=0"));
        assert_eq!(sw_plan.effective_super_res, "off");
        assert_eq!(sw_plan.tier, "off");
        assert!(!sw_plan.active_shaders.iter().any(|n|n.contains("ArtCNN")));
        assert!(!sw_plan.vf_entries.iter().any(|n|n.contains("d3d11vpp")));
        assert!(sw_plan.effective_hwdec.contains("软解"));

        let mut hw_req = mk_req("art_cnn_c4_f32", "off", false);
        hw_req.hwdec_mode = "vulkan".into();
        let hw_plan = resolve_native_launch_plan(&env, &hw_req).unwrap();
        assert!(hw_plan.args.iter().any(|a| a == "--hwdec=d3d11va-copy"));
        assert!(hw_plan.args.iter().any(|a| a == "--hwdec-codecs=all"));
        assert!(hw_plan.args.iter().any(|a| a == "--vd-lavc-dr=yes"));
        assert!(hw_plan.args.iter().any(|a| a == "--gpu-api=vulkan"));
        assert!(hw_plan.effective_hwdec.contains("Vulkan"));

        let mut d3d_req = mk_req("art_cnn_c4_f32", "off", false);
        d3d_req.hwdec_mode = "d3d11".into();
        let d3d_plan = resolve_native_launch_plan(&env, &d3d_req).unwrap();
        assert!(d3d_plan.args.iter().any(|a| a == "--hwdec=d3d11va,nvdec-copy,d3d11va-copy,auto-safe"));
        assert!(d3d_plan.args.iter().any(|a| a == "--d3d11va-zero-copy=yes"));
        assert!(d3d_plan.args.iter().any(|a| a == "--hwdec-codecs=all"));
        assert!(!d3d_plan.args.iter().any(|a| a.starts_with("--d3d11-output-format=")));
        assert!(d3d_plan.args.iter().any(|a| a == "--vd-lavc-dr=yes"));
        assert!(d3d_plan.args.iter().any(|a| a == "--demuxer-max-bytes=256MiB"));
        assert!(d3d_plan.args.iter().any(|a| a == "--demuxer-readahead-secs=25"));
        assert!(d3d_plan.args.iter().any(|a| a == "--gpu-api=d3d11"));
        assert!(d3d_plan.effective_hwdec.contains("D3D11"));

        // VapourSynth path must strictly stay on d3d11va-copy without zero-copy flag.
        let fake_vpy = shaders.join("span.vpy");
        std::fs::write(&fake_vpy, b"# vpy").unwrap();
        let vs_env = NativeLaunchEnv {
            l4_span_vpy: Some(&fake_vpy),
            ..env
        };
        let mut vs_req = mk_req("span_onnx", "off", false);
        vs_req.hwdec_mode = "d3d11".into();
        let vs_plan = resolve_native_launch_plan(&vs_env, &vs_req).unwrap();
        assert!(vs_plan.uses_vapoursynth);
        assert!(vs_plan.args.iter().any(|a| a == "--hwdec=d3d11va-copy"));
        assert!(!vs_plan.args.iter().any(|a| a == "--d3d11va-zero-copy=yes"));

        let _ = std::fs::remove_dir_all(&shaders);
    }

    fn temp_shaders_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("biro-mpv-plan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "FSR.glsl",
            "cas.glsl",
            "letterbox_purify.glsl",
            "alpha_deblend_purify.glsl",
            "split_compare.glsl",
            "ArtCNN_C4F16.glsl",
            "ArtCNN_C4F32.glsl",
            "Anime4K_Clamp_Highlights.glsl",
            "Anime4K_Restore_CNN_S.glsl",
            "Anime4K_Upscale_CNN_x2_S.glsl",
            "Anime4K_Restore_CNN_L.glsl",
            "Anime4K_Upscale_CNN_x2_L.glsl",
            "Anime4K_Restore_CNN_M.glsl",
            "Anime4K_Upscale_CNN_x2_M.glsl",
            "Biro_Anime4K_S_Guarded.glsl",
            "Biro_Anime4K_M_Guarded.glsl",
            "Biro_Anime4K_L_Guarded.glsl",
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
            cache_root:None, vapoursynth_dir: Some(&shaders),
            rife_vpy: None, rife_heavy_vpy: None,
            l4_span_vpy: None,
            l4_realesrgan_vpy: None,
            artcnn_dml_vpy:None,l4_animejanai_vpy:None,
            tensorrt_ready: false,
            tensorrt_plugins_dir: None,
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

        // Low-level resolver remains available for isolated path diagnostics,
        // but a missing compatible device or incompatible filter must not
        // launch an unrelated shader. Public unproved RTX remains gated.
        let unsupported_env=NativeLaunchEnv{is_discrete_gpu:false,..env.clone()};
        let unsupported=resolve_native_launch_plan(&unsupported_env,&mk_req("rtx_vsr","off",false)).unwrap();
        assert_eq!(unsupported.effective_super_res,"off");
        assert_eq!(unsupported.tier,"off");
        assert!(!unsupported.active_shaders.iter().any(|n|n.contains("ArtCNN")));
        assert!(!unsupported.vf_entries.iter().any(|n|n.contains("d3d11vpp")));
        let rife=shaders.join("owned-fixture-rife.vpy");
        std::fs::write(&rife,b"# synthetic path fixture; never executed").unwrap();
        let conflict_env=NativeLaunchEnv{rife_vpy:Some(rife.as_path()),..env.clone()};
        let conflict=resolve_native_launch_plan(&conflict_env,&mk_req("rtx_vsr","rife_v4_25_lite",false)).unwrap();
        assert!(conflict.uses_vapoursynth);
        assert_eq!(conflict.effective_super_res,"off");
        assert_eq!(conflict.tier,"off");
        assert!(!conflict.active_shaders.iter().any(|n|n.contains("ArtCNN")));
        assert!(!conflict.vf_entries.iter().any(|n|n.contains("d3d11vpp")));
        let _ = std::fs::remove_dir_all(&shaders);
    }

    #[test]
    fn resolves_l4_span_and_enforces_rife_vram_mutual_exclusion() {
        let shaders = temp_shaders_dir();
        let span_vpy = PathBuf::from(r"C:\Biro\enhancer-pack\scripts\sr_l4_span.vpy");
        let rife_vpy = PathBuf::from(r"C:\Biro\enhancer-pack\scripts\rife_v4_25_lite.vpy");

        // 6GB dGPU with L4 pack installed: L4 SPAN works, L4 + RIFE downgrades RIFE to display_resample
        let env_6gb = NativeLaunchEnv {
            shaders_dir: &shaders,
            cache_root:None, vapoursynth_dir: None,
            rife_vpy: Some(&rife_vpy), rife_heavy_vpy: None,
            l4_span_vpy: Some(&span_vpy),
            l4_realesrgan_vpy: None,
            artcnn_dml_vpy:None,l4_animejanai_vpy:None,
            tensorrt_ready: false,
            tensorrt_plugins_dir: None,
            vram_mb: 6144,
            is_discrete_gpu: true,
        };
        let plan_6gb = resolve_native_launch_plan(&env_6gb, &mk_req("span_onnx", "rife_v4_25_lite", false)).unwrap();
        assert_eq!(plan_6gb.tier, "L4");
        assert_eq!(plan_6gb.effective_super_res, "span_onnx");
        assert_eq!(plan_6gb.effective_interp, "display_resample");
        assert!(plan_6gb.args.iter().any(|a| a == r#"--vf-append=vapoursynth=file="C:/Biro/enhancer-pack/scripts/sr_l4_span.vpy""#));
        assert_eq!(
            plan_6gb.vf_entries,
            vec![r#"vapoursynth=file="C:/Biro/enhancer-pack/scripts/sr_l4_span.vpy""#]
        );
        assert!(!plan_6gb.args.iter().any(|a| a.contains("rife_v4_25_lite.vpy")));
        assert!(plan_6gb.warnings.iter().any(|w| w.contains("互斥")));

        // 12GB dGPU (>=10240 MB): L4 SPAN + RIFE allowed concurrently with escaped file="..." paths
        let env_12gb = NativeLaunchEnv {
            vram_mb: 12288,
            ..env_6gb
        };
        let plan_12gb = resolve_native_launch_plan(&env_12gb, &mk_req("span_onnx", "rife_v4_25_lite", false)).unwrap();
        assert_eq!(plan_12gb.tier, "L4");
        assert_eq!(plan_12gb.effective_super_res, "span_onnx");
        assert_eq!(plan_12gb.effective_interp, "rife_v4_25_lite");
        let legacy=resolve_native_launch_plan(&env_12gb,&mk_req("off","rife_lite_half_scale",false)).unwrap();
        assert_eq!(legacy.effective_interp,"display_resample");
        assert!(!legacy.vf_entries.iter().any(|entry|entry.contains("rife_v4_25_lite.vpy")));

        assert!(plan_12gb.args.iter().any(|a| a == r#"--vf-append=vapoursynth=file="C:/Biro/enhancer-pack/scripts/sr_l4_span.vpy""#));
        assert!(plan_12gb.args.iter().any(|a| a == r#"--vf-append=vapoursynth=file="C:/Biro/enhancer-pack/scripts/rife_v4_25_lite.vpy""#));
        assert!(plan_12gb.warnings.is_empty());
        assert!(plan_12gb.vf_entries[0].contains("rife_v4_25_lite.vpy"));
        assert!(plan_12gb.vf_entries[1].contains("sr_l4_span.vpy"));

        let _ = std::fs::remove_dir_all(&shaders);
    }

    #[test]
    fn l4_keeps_original_when_pack_missing_or_vram_too_low() {
        let shaders = temp_shaders_dir();
        let span_vpy = PathBuf::from(r"C:\Biro\enhancer-pack\scripts\sr_l4_span.vpy");

        // Missing trusted model on 6GB+ GPU must not substitute an unrelated shader.
        let env_missing = NativeLaunchEnv {
            shaders_dir: &shaders,
            cache_root:None, vapoursynth_dir: None,
            rife_vpy: None, rife_heavy_vpy: None,
            l4_span_vpy: None,
            l4_realesrgan_vpy: None,
            artcnn_dml_vpy:None,l4_animejanai_vpy:None,
            tensorrt_ready: false,
            tensorrt_plugins_dir: None,
            vram_mb: 6144,
            is_discrete_gpu: true,
        };
        assert_eq!(default_sr(),"off");
        let fb_span = resolve_native_launch_plan(&env_missing, &mk_req("span_onnx", "off", false)).unwrap();
        assert_eq!(fb_span.tier, "off");
        assert_eq!(fb_span.effective_super_res, "off");
        assert!(fb_span.active_shaders.is_empty());
        assert!(fb_span.vf_entries.is_empty());
        assert!(fb_span.warnings.iter().any(|w|w.contains("span_onnx")&&w.contains("保留原画")));

        let fb_anime = resolve_native_launch_plan(&env_missing, &mk_req("animejanai_onnx", "off", false)).unwrap();
        assert_eq!(fb_anime.tier, "off");
        assert_eq!(fb_anime.effective_super_res, "off");
        assert!(fb_anime.active_shaders.is_empty());
        assert!(fb_anime.vf_entries.is_empty());

        // <6GB GPU even with L4 script present -> blocked, preserve original.
        let env_4gb = NativeLaunchEnv {
            shaders_dir: &shaders,
            cache_root:None, vapoursynth_dir: None,
            rife_vpy: None, rife_heavy_vpy: None,
            l4_span_vpy: Some(&span_vpy),
            l4_realesrgan_vpy: None,
            artcnn_dml_vpy:None,l4_animejanai_vpy:None,
            tensorrt_ready: false,
            tensorrt_plugins_dir: None,
            vram_mb: 4096,
            is_discrete_gpu: true,
        };
        let blocked = resolve_native_launch_plan(&env_4gb, &mk_req("span_onnx", "off", false)).unwrap();
        assert_eq!(blocked.tier, "off");
        assert_eq!(blocked.effective_super_res, "off");
        assert!(blocked.active_shaders.is_empty());
        assert!(blocked.vf_entries.is_empty());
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

    #[test]
    fn maps_window_rect_to_video_uv_for_scope_letterbox_and_4_3_pillarbox() {
        // 1) 16:9 window (1920x1080) playing 2.39:1 scope (1920x804, mt=138, mb=138)
        let scope = OsdDimensions {
            w: 1920.0,
            h: 1080.0,
            ml: 0.0,
            mr: 0.0,
            mt: 138.0,
            mb: 138.0,
        };
        // Normalized UI box covering exact center-right half of active height
        let uv_norm = map_window_rect_to_video_uv(&scope, 0.5, 0.5, 0.25, 0.25).unwrap();
        assert!((uv_norm[0] - 0.5).abs() < 1e-6);
        assert!((uv_norm[1] - 0.5).abs() < 1e-6);
        assert!((uv_norm[2] - 0.75).abs() < 1e-6);
        assert!((uv_norm[3] - (672.0 / 804.0)).abs() < 1e-6);
        // Pixel box covering full right half of active video
        let uv_px = map_window_rect_to_video_uv(&scope, 960.0, 138.0, 960.0, 804.0).unwrap();
        assert!((uv_px[0] - 0.5).abs() < 1e-6);
        assert!(uv_px[1].abs() < 1e-6);
        assert!((uv_px[2] - 1.0).abs() < 1e-6);
        assert!((uv_px[3] - 1.0).abs() < 1e-6);
        // Box strictly inside top letterbox bar returns None
        assert_eq!(map_window_rect_to_video_uv(&scope, 0.1, 0.0, 0.5, 0.1), None);

        // 2) 16:9 window (1920x1080) playing 4:3 pillarbox (1440x1080, ml=240, mr=240)
        let pillar = OsdDimensions {
            w: 1920.0,
            h: 1080.0,
            ml: 240.0,
            mr: 240.0,
            mt: 0.0,
            mb: 0.0,
        };
        // Normalized box matching exact active 4:3 video region [0.125..0.875] -> [0..1]
        let uv_p = map_window_rect_to_video_uv(&pillar, 0.125, 0.0, 0.75, 1.0).unwrap();
        assert!(uv_p[0].abs() < 1e-6);
        assert!(uv_p[1].abs() < 1e-6);
        assert!((uv_p[2] - 1.0).abs() < 1e-6);
        assert!((uv_p[3] - 1.0).abs() < 1e-6);
        // Pixel box covering left half of active 4:3 region, bottom half height
        let uv_p_px = map_window_rect_to_video_uv(&pillar, 240.0, 540.0, 720.0, 540.0).unwrap();
        assert!(uv_p_px[0].abs() < 1e-6);
        assert!((uv_p_px[1] - 0.5).abs() < 1e-6);
        assert!((uv_p_px[2] - 0.5).abs() < 1e-6);
        assert!((uv_p_px[3] - 1.0).abs() < 1e-6);
        // Box strictly inside left black pillar returns None
        assert_eq!(map_window_rect_to_video_uv(&pillar, 0.0, 0.2, 0.1, 0.5), None);

        // parse_osd_dimensions handles standard mpv JSON payload
        let parsed = parse_osd_dimensions(&json!({
            "w": 1920, "h": 1080, "ml": 240, "mr": 240, "mt": 0, "mb": 0, "aspect": 1.777
        }))
        .unwrap();
        assert_eq!(parsed, pillar);
    }

    #[test]
    fn resolves_3d_cube_lut_rife_subtitle_protection_and_aggregated_shader_opts() {
        let root = std::env::temp_dir().join(format!("biro-mpv-cube-{}", uuid::Uuid::new_v4()));
        let shaders = root.join("shaders");
        let luts = root.join("luts");
        std::fs::create_dir_all(&shaders).unwrap();
        std::fs::create_dir_all(&luts).unwrap();
        for f in [
            "FSR.glsl",
            "cas.glsl",
            "ArtCNN_C4F32.glsl",
            "letterbox_purify.glsl",
            "alpha_deblend_purify.glsl",
            "split_compare.glsl",
        ] {
            std::fs::write(shaders.join(f), b"// shader").unwrap();
        }
        let cube_file = luts.join("cinema_vivid.cube");
        std::fs::write(&cube_file, b"LUT_3D_SIZE 2\n0 0 0\n").unwrap();
        let rife_vpy = root.join("rife_v4_25_lite.vpy");

        let env = NativeLaunchEnv {
            shaders_dir: &shaders,
            cache_root:None, vapoursynth_dir: None,
            rife_vpy: Some(&rife_vpy), rife_heavy_vpy: None,
            l4_span_vpy: None,
            l4_realesrgan_vpy: None,
            artcnn_dml_vpy:None,l4_animejanai_vpy:None,
            tensorrt_ready: false,
            tensorrt_plugins_dir: None,
            vram_mb: 8192,
            is_discrete_gpu: true,
        };

        let mut req = mk_req("cinema", "rife_v4_25_lite", false);
        req.lut = "cinema_vivid".into();
        req.clean_letterbox = true;
        req.letterbox_top = Some(0.125);
        req.letterbox_bottom = Some(0.125);
        req.split_compare = Some(0.5);
        req.alpha_purify = Some(AlphaPurifyParams {
            enabled: true,
            roi: [0.72, 0.04, 0.96, 0.14],
            alpha: 0.36,
            w_rgb: [0.92, 0.90, 0.85],
            feather: 3.0,
            protect_bottom_subs: true,
        });

        let plan = resolve_native_launch_plan(&env, &req).unwrap();
        // True 3D .cube LUT applied instead of coarse eq args
        assert_eq!(plan.lut_cube_path.as_deref(), Some(cube_file.as_path()));
        assert!(plan.args.iter().any(|a| a == &format!("--lut={}", cube_file.to_string_lossy())));
        assert!(plan.args.iter().any(|a| a == "--lut-type=normalized"));
        assert!(!plan.args.iter().any(|a| a.starts_with("--contrast=")));
        // RIFE enforces subtitle protection
        assert!(plan.args.iter().any(|a| a == "--blend-subtitles=no"));
        // Strict shader ordering: letterbox -> alpha_deblend -> SR -> split_compare
        assert_eq!(
            plan.active_shaders,
            vec![
                "letterbox_purify.glsl",
                "alpha_deblend_purify.glsl",
                "ArtCNN_C4F32.glsl",
                "split_compare.glsl",
            ]
        );
        // Aggregated single --glsl-shader-opts string carries all params
        let opts_arg = plan
            .args
            .iter()
            .find(|a| a.starts_with("--glsl-shader-opts="))
            .expect("aggregated --glsl-shader-opts expected");
        for needle in [
            "split_pos=0.500",
            "letterbox_top=0.1250",
            "letterbox_bottom=0.1250",
            "wm_enabled=1.0",
            "wm_x0=0.72000",
            "wm_alpha=0.3600",
            "wm_wr=0.9200",
            "protect_bottom_subs=1.0",
        ] {
            assert!(opts_arg.contains(needle), "missing {needle} in {opts_arg}");
        }

        // Verify 4-tier preset group mapping
        assert_eq!(canonical_sr_tier_group("fsr_easu"), "light");
        assert_eq!(canonical_sr_tier_group("cas_light"), "light");
        assert_eq!(canonical_sr_tier_group("rtx_vsr"), "cinema");
        assert_eq!(canonical_sr_tier_group("art_cnn_c4_f32"), "cinema");
        assert_eq!(canonical_sr_tier_group("anime4k_large"), "anime");
        assert_eq!(canonical_sr_tier_group("span_onnx"), "flagship");
        assert_eq!(canonical_sr_tier_group("animejanai_onnx"), "flagship");

        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]#[test]
fn purify_compat_only_observed_original_same_source_8bit_709(){
    let path="http://127.0.0.1:1/api/media/owned";
    let raw=json!({"w":320,"h":180,"pixelformat":"d3d11","hw-pixelformat":"nv12","primaries":"bt.709","colormatrix":"bt.709","gamma":"bt.1886","colorlevels":"limited","chroma-location":"mpeg2/4/h264","rotate":0});
    let mut p=std::collections::HashMap::from([("path".into(),json!(path)),("vo-configured".into(),json!(true)),("current-vo".into(),json!("gpu-next")),("vf".into(),json!([])),("glsl-shaders".into(),json!([])),("container-fps".into(),json!(24)),("video-dec-params".into(),raw.clone()),("video-params".into(),raw.clone()),("video-out-params".into(),raw),("track-list".into(),json!([{"type":"video","codec":"h264","selected":true}]))]);
    assert_eq!(purify_compat_original_signal(&p,path),Some(0));
    assert_eq!(purify_compat_original_signal(&p,"different"),None);
    for (k,v) in [("vf",json!([{}])),("glsl-shaders",json!(["other"])),("container-fps",json!(60)),("track-list",json!([{"type":"video","codec":"h264","selected":true},{"type":"sub","selected":false}])),("video-out-params",json!({"w":640,"h":360})),("vo-configured",Value::Null)]{
        let mut z=p.clone();z.insert(k.into(),v);assert!(purify_compat_original_signal(&z,path).is_none(),"{k}");
    }
    for (k,v) in [("hw-pixelformat","p010"),("gamma","pq"),("colorlevels","full"),("colormatrix","bt.2020")]{let mut z=p.clone();z.get_mut("video-dec-params").unwrap()[k]=json!(v);assert!(purify_compat_original_signal(&z,path).is_none());}
    p.insert("track-list".into(),json!([{"type":"video","codec":"h264","selected":true},{"type":"audio","codec":"aac","selected":true}]));
    assert_eq!(purify_compat_original_signal(&p,path),Some(1));
}

#[cfg(test)] mod artcnn_relaunch_receipt_tests{
 use super::*;
 #[test]fn artcnn_receipt_rejects_wrong_token_load_session_wid_mode_source_replay_or_expiry(){
   let a=ArtReceipt{nonce:"t".into(),session:"s".into(),load:9,wid:5,path:"p".into(),mode:"artcnn_dml_c4f16".into(),size:(320,180),at:std::time::Instant::now()};
   let tag=ArtRelaunchReq{ticket:"t".into(),session_id:"s".into(),load_id:9};let m="artcnn_dml_c4f16";
   assert!(a.allows(&tag,"p",m,5,"s"));
   for (p,mode,wid,sid) in [("q",m,5,"s"),("p","artcnn_dml_c4f32",5,"s"),("p",m,6,"s"),("p",m,5,"different")]{assert!(!a.allows(&tag,p,mode,wid,sid));}
   for t in [ArtRelaunchReq{ticket:"foreign".into(),..tag.clone()},ArtRelaunchReq{load_id:10,..tag.clone()},ArtRelaunchReq{session_id:"foreign".into(),..tag.clone()}]{assert!(!a.allows(&t,"p",m,5,"s"));}
   let mut expired=a.clone();expired.at=std::time::Instant::now()-std::time::Duration::from_secs(21);assert!(!expired.allows(&tag,"p",m,5,"s"));
 }
}

#[cfg(test)]#[test]fn artcnn_exact_manual_device_mode_scope(){
 let g="NVIDIA GeForce RTX 3060 Laptop GPU";let k="artcnn_dml_c4f16";
 assert_eq!(art_manual_allowed(k,true,"off",g,Some((1920,1080))),cfg!(windows));
 assert_eq!(art_manual_allowed(k,false,"off","AMD Radeon RX 7800 XT",Some((1280,720))),cfg!(windows));
 assert_eq!(art_manual_allowed(k,false,"off",g,None),cfg!(windows));
 for (k,m,i,gpu,sz) in [(k,true,"off","",Some((1280,720))),(k,true,"off",g,Some((3840,2160))),("art_cnn_c4_f16",true,"off",g,Some((1280,720)))]{assert!(!art_manual_allowed(k,m,i,gpu,sz));}
}

#[cfg(test)]
#[test]
fn purify_erase_shader_opts_clamps_and_arms_multi_boxes() {
    let disabled = build_erase_shader_opts(true, &[]);
    assert!(disabled.starts_with("erase_enabled=0.0,"));
    let active = build_erase_shader_opts(
        true,
        &[
            [0.31, 0.70, 0.69, 0.78],
            [0.80, 0.03, 0.96, 0.11],
            [0.5, 0.5, 0.5, 0.5], // degenerate box filtered out
        ],
    );
    assert!(active.starts_with("erase_enabled=1.0,"));
    assert!(active.contains("e0_x0=0.31000,e0_y0=0.70000,e0_x1=0.69000,e0_y1=0.78000"));
    assert!(active.contains("e1_x0=0.80000,e1_y0=0.03000,e1_x1=0.96000,e1_y1=0.11000"));
    assert!(active.contains("e2_x0=0.00000,e2_y0=0.00000,e2_x1=0.00000,e2_y1=0.00000"));
}
