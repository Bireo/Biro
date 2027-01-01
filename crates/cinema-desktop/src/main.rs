//! Personal Cinema · Native Windows 11 Desktop Application (`PersonalCinema.exe`)
//!
//! Architecture:
//! - Runs the full embedded Rust `cinema-server` (live multi-source VOD aggregator, lossless 4-signal + 4KB TS
//!   M3U8 purifier, RAM manifest/segment prefetcing, 500MB WebP LRU image cache, SQLite persistence, Local/NAS SMB/
//!   WebDAV/Alist/Jellyfin/Emby/Stremio, DXGI 1.6 hardware probe, DLNA & LAN Handoff) on an ephemeral loopback port.
//! - Hosts the full WebGL 2.0 5-Pass (Pass 0 Lossless Purification + 4-Pass Edge-Aware MEMC & Crisp 4K SR) UI
//!   inside a hardware-accelerated native WebView2 window with Windows 11 DWM rounded corners, synced dark/light
//!   frame, frameless titlebar drag & Aero Snap, native Always-on-Top Mini-Window PiP, borderless OS fullscreen,
//!   and Win32 native folder picker (`IFileOpenDialog`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Prefer high-performance discrete GPU (NVIDIA RTX / AMD dGPU) on Windows Optimus hybrid laptops
// so WebView2 activates native Tensor-Core RTX Video Super Resolution & RTX Video HDR instead of iGPU!
#[cfg(target_os = "windows")]
#[unsafe(no_mangle)]
#[used]
#[allow(non_upper_case_globals)]
pub static NvOptimusEnablement: u32 = 1;

#[cfg(target_os = "windows")]
#[unsafe(no_mangle)]
#[used]
#[allow(non_upper_case_globals)]
pub static AmdPowerXpressRequestHighPerformance: i32 = 1;

mod native_video_host;
mod platform_runtime;

use native_video_host::{NativeHostInfo, NativeVideoHost};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Fullscreen, Icon, Window, WindowBuilder};
use wry::{NewWindowResponse, Theme as WryTheme, WebContext, WebViewBuilder};

#[cfg(target_os = "windows")]
use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
#[cfg(target_os = "windows")]
use wry::WebViewBuilderExtWindows;

#[derive(Debug)]
enum UserEvent {
    Ipc { is_player: bool, raw: String },
    FolderPicked(String),
    CloudAuthProbe { provider: String, token: String, force: bool },
}

#[derive(Debug, Deserialize)]
struct IpcMessage {
    cmd: String,
    #[serde(default)]
    theme: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    payload: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    provider: Option<String>,
}

fn cloud_auth_provider_spec(provider: &str) -> Option<(&'static str, &'static str, &'static [&'static str])> {
    match provider.trim().to_ascii_lowercase().as_str() {
        "quark" => Some(("夸克网盘", "https://pan.quark.cn/", &["quark.cn"])),
        "uc" => Some(("UC 网盘", "https://drive.uc.cn/", &["uc.cn"])),
        "baidu" => Some(("百度网盘", "https://pan.baidu.com/disk/main", &["baidu.com"])),
        "aliyun" => Some(("阿里云盘", "https://www.alipan.com/drive", &["alipan.com", "aliyundrive.com"])),
        "123" => Some(("123 云盘", "https://www.123pan.com/", &["123pan.com", "123684.com", "123865.com", "123912.com"])),
        "115" => Some(("115 网盘", "https://115.com/", &["115.com", "115cdn.com"])),
        "tianyi" => Some(("天翼云盘", "https://cloud.189.cn/", &["189.cn"])),
        "xunlei" => Some(("迅雷云盘", "https://pan.xunlei.com/", &["xunlei.com"])),
        "mobile" => Some(("移动云盘", "https://yun.139.com/", &["139.com"])),
        "pikpak" => Some(("PikPak", "https://mypikpak.com/", &["mypikpak.com", "pikpak.me"])),
        _ => None,
    }
}

fn extract_cloud_auth_credential(
    provider: &str,
    cookie_header: &str,
    token: &str,
    force: bool,
) -> Option<String> {
    let tok = token.trim();
    let ck = cookie_header.trim();
    match provider {
        "quark" | "uc" => {
            if ck.contains("__pus=") || ck.contains("__puus=") || (force && !ck.is_empty()) {
                Some(ck.to_string())
            } else {
                None
            }
        }
        "baidu" => {
            if (ck.contains("BDUSS=") && ck.contains("STOKEN="))
                || (force && (ck.contains("BDUSS=") || !ck.is_empty()))
            {
                Some(ck.to_string())
            } else {
                None
            }
        }
        "123" => {
            if !tok.is_empty() && tok.len() >= 16 {
                Some(tok.to_string())
            } else if force && !tok.is_empty() {
                Some(tok.to_string())
            } else {
                // Also inspect sso-token in cookies if user forced extraction on newer 123pan web
                if force && !ck.is_empty() {
                    Some(ck.to_string())
                } else {
                    None
                }
            }
        }
        "aliyun" => {
            if !tok.is_empty() && tok.len() >= 16 {
                Some(tok.to_string())
            } else {
                None
            }
        }
        "115" => {
            if (ck.contains("UID=") && ck.contains("CID=") && ck.contains("SEID="))
                || (force && !ck.is_empty())
            {
                Some(ck.to_string())
            } else {
                None
            }
        }
        "tianyi" => {
            if ck.contains("COOKIE_LOGIN_USER=") || (force && !ck.is_empty()) {
                Some(ck.to_string())
            } else {
                None
            }
        }
        _ => {
            if !tok.is_empty() {
                Some(tok.to_string())
            } else if force && !ck.is_empty() {
                Some(ck.to_string())
            } else {
                None
            }
        }
    }
}

fn build_cloud_auth_window(
    event_loop: &tao::event_loop::EventLoopWindowTarget<UserEvent>,
    auth_web_context: &mut WebContext,
    provider: &str,
    proxy: tao::event_loop::EventLoopProxy<UserEvent>,
    main_pos: Option<PhysicalPosition<i32>>,
) -> Result<(Window, wry::WebView), String> {
    let (label, login_url, _) =
        cloud_auth_provider_spec(provider).ok_or_else(|| "不支持的网盘类型".to_string())?;
    let mut wb = WindowBuilder::new()
        .with_title(format!("Biro 授权登录 · {label}（登录完成后自动提取）"))
        .with_inner_size(LogicalSize::new(560.0, 760.0))
        .with_min_inner_size(LogicalSize::new(420.0, 520.0))
        .with_resizable(true)
        .with_visible(true);
    if let Some(icon) = load_window_icon() {
        wb = wb.with_window_icon(Some(icon));
    }
    let awin = wb
        .build(event_loop)
        .map_err(|e| format!("无法打开登录窗口: {e}"))?;
    if let Some(mp) = main_pos {
        awin.set_outer_position(PhysicalPosition::new(mp.x + 120, mp.y + 40));
    }
    let prov_owned = provider.to_ascii_lowercase();
    let prov_js = serde_json::to_string(&prov_owned).unwrap_or_else(|_| "\"\"".into());
    let init_js = format!(
        r#"(function(){{
  const PROV = {prov_js};
  function readToken(){{
    try {{
      if (PROV === '123') {{
        return String(localStorage.getItem('authorToken') || localStorage.getItem('Authorization') || '').replace(/^Bearer\s+/i, '').trim();
      }}
      if (PROV === 'aliyun') {{
        const raw = localStorage.getItem('token');
        if (raw) {{ const obj = JSON.parse(raw); return String(obj.refresh_token || '').trim(); }}
      }}
      if (PROV === 'pikpak') {{
        for (let i = 0; i < localStorage.length; i++) {{
          const k = localStorage.key(i) || '';
          if (k.startsWith('credentials_')) {{
            try {{ const v = JSON.parse(localStorage.getItem(k) || '{{}}'); if (v.refresh_token) return String(v.refresh_token); }} catch(_e){{}}
          }}
        }}
      }}
    }} catch(_e){{}}
    return '';
  }}
  function sendProbe(force){{
    try {{
      window.ipc && window.ipc.postMessage(JSON.stringify({{
        cmd: 'cloud_auth_probe',
        provider: PROV,
        payload: readToken(),
        enabled: !!force
      }}));
    }} catch(_e){{}}
  }}
  function mountBar(){{
    if (!document.body || document.getElementById('__biro_auth_bar')) return;
    const bar = document.createElement('div');
    bar.id = '__biro_auth_bar';
    bar.style.cssText = 'position:fixed;left:50%;bottom:16px;transform:translateX(-50%);z-index:2147483647;display:flex;align-items:center;gap:10px;padding:8px 14px;border-radius:999px;background:rgba(16,18,24,0.92);color:#fff;font:500 13px/1.2 -apple-system,Segoe UI,sans-serif;box-shadow:0 8px 28px rgba(0,0,0,0.45);border:1px solid rgba(255,255,255,0.16);backdrop-filter:blur(12px)';
    bar.innerHTML = '<span>登录完成后将自动捕获凭证</span><button id="__biro_auth_now" type="button" style="border:none;border-radius:999px;padding:5px 12px;background:#fff;color:#111;font-weight:700;cursor:pointer;font-size:12px">我已登录 · 立即提取</button>';
    document.body.appendChild(bar);
    const btn = document.getElementById('__biro_auth_now');
    if (btn) btn.addEventListener('click', function(){{ sendProbe(true); }});
  }}
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mountBar);
  else mountBar();
  setInterval(function(){{ mountBar(); sendProbe(false); }}, 1500);
}})();"#
    );
    let prov_ipc = prov_owned.clone();
    let builder = WebViewBuilder::new_with_web_context(auth_web_context)
        .with_url(login_url)
        .with_clipboard(true)
        .with_initialization_script(&init_js)
        .with_ipc_handler(move |req| {
            if let Ok(m) = serde_json::from_str::<IpcMessage>(req.body()) {
                if m.cmd == "cloud_auth_probe" {
                    let _ = proxy.send_event(UserEvent::CloudAuthProbe {
                        provider: m.provider.unwrap_or_else(|| prov_ipc.clone()),
                        token: m.payload.unwrap_or_default(),
                        force: m.enabled.unwrap_or(false),
                    });
                }
            }
        });
    let awv = builder
        .build(&awin)
        .map_err(|e| format!("初始化登录 WebView 失败: {e}"))?;
    Ok((awin, awv))
}

fn is_allowed_external_url(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.len() > 2048 || s.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return false;
    }
    let rest = if let Some(r) = s.strip_prefix("https://").or_else(|| {
        s.get(..8)
            .filter(|p| p.eq_ignore_ascii_case("https://"))
            .map(|_| &s[8..])
    }) {
        r
    } else if let Some(r) = s.strip_prefix("http://").or_else(|| {
        s.get(..7)
            .filter(|p| p.eq_ignore_ascii_case("http://"))
            .map(|_| &s[7..])
    }) {
        r
    } else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && !host.contains('@')
}

fn is_local_app_navigation(raw: &str, app_origin: &str) -> bool {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("about:blank") || s.starts_with("blob:") {
        return true;
    }
    let origin = app_origin.trim_end_matches('/');
    if let Some(tail) = s.strip_prefix(origin) {
        return tail.is_empty()
            || tail.starts_with('/')
            || tail.starts_with('?')
            || tail.starts_with('#');
    }
    false
}

fn open_external_url_os(raw: &str) -> bool {
    let trimmed = raw.trim();
    if !is_allowed_external_url(trimmed) {
        tracing::warn!("blocked disallowed external URL: {}", trimmed);
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let wide: Vec<u16> = OsStr::new(trimmed).encode_wide().chain(Some(0)).collect();
        let hinst = unsafe {
            ShellExecuteW(
                None,
                windows::core::w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        let ok = (hinst.0 as isize) > 32;
        if !ok {
            tracing::warn!("ShellExecuteW failed ({}) for URL: {}", hinst.0 as isize, trimmed);
        }
        return ok;
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = trimmed;
        false
    }
}

#[derive(Debug, Clone)]
struct SavedWindowGeom {
    outer_pos: PhysicalPosition<i32>,
    inner_size: PhysicalSize<u32>,
    was_maximized: bool,
    was_pinned: bool,
}

#[derive(Debug, Default, Deserialize)]
struct BootstrapStorageLocation {
    #[serde(default)]
    data_root: String,
    #[serde(default)]
    torrent_dir: String,
}

fn load_bootstrap_storage_location() -> BootstrapStorageLocation {
    let cfg_path = std::env::var("LOCALAPPDATA")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| PathBuf::from(s.trim()).join("Biro").join("storage_location.json"))
        .unwrap_or_else(|| std::env::temp_dir().join("Biro").join("storage_location.json"));
    std::fs::read_to_string(cfg_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<BootstrapStorageLocation>(&raw).ok())
        .unwrap_or_default()
}

fn resolve_data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("CINEMA_DATA_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    let boot = load_bootstrap_storage_location();
    let configured = boot.data_root.trim();
    if !configured.is_empty() {
        return PathBuf::from(configured);
    }
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let trimmed = local_app.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("Biro").join("data");
        }
    }
    std::env::temp_dir().join("Biro").join("data")
}

fn resolve_webview_dir() -> PathBuf {
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local_app).join("Biro").join("webview2");
    }
    std::env::temp_dir().join("Biro").join("webview2")
}

fn resolve_web_root() -> PathBuf {
    if let Ok(custom) = std::env::var("CINEMA_WEB_ROOT") {
        let p = PathBuf::from(custom);
        if p.join("index.html").is_file() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let installed = exe_dir.join("web");
            if installed.join("index.html").is_file() {
                return installed;
            }
            let dev_up = exe_dir.join("..").join("..").join("apps").join("cinema_web");
            if dev_up.join("index.html").is_file() {
                return dev_up;
            }
        }
    }
    let cwd_web = PathBuf::from("apps").join("cinema_web");
    if cwd_web.join("index.html").is_file() {
        return cwd_web;
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("apps")
        .join("cinema_web")
}

/// Ensures bundled GLSL shaders (`letterbox_purify.glsl`, `alpha_deblend_purify.glsl`, `split_compare.glsl`, `FSR.glsl`, `cas.glsl`)
/// are mirrored into `<data_dir>/assets/shaders` so `CinemaCore` plans always resolve valid paths on disk.
fn sync_bundled_shaders(data_dir: &Path) {
    let dst_dir = data_dir.join("assets").join("shaders");
    let _ = std::fs::create_dir_all(&dst_dir);
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("assets").join("shaders"));
        }
    }
    candidates.push(PathBuf::from("assets").join("shaders"));
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets")
            .join("shaders"),
    );

    for src_dir in candidates {
        if let Ok(entries) = std::fs::read_dir(&src_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("glsl") {
                    if let Some(name) = path.file_name() {
                        let _ = std::fs::copy(&path, dst_dir.join(name));
                    }
                }
            }
            break;
        }
    }
}

fn load_window_icon() -> Option<Icon> {
    let png_bytes = include_bytes!("../../../assets/icons/biro_icon_256.png");
    let decoded = image::load_from_memory(png_bytes).ok()?.to_rgba8();
    let (w, h) = decoded.dimensions();
    Icon::from_rgba(decoded.into_raw(), w, h).ok()
}

#[cfg(target_os = "windows")]
fn apply_dwm_chrome(window: &Window, dark: bool, rounded: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE,
    };

    let hwnd = HWND(window.hwnd() as *mut _);
    let dark_val: i32 = if dark { 1 } else { 0 };
    let corner_val: u32 = if rounded {
        DWMWCP_ROUND.0 as u32
    } else {
        DWMWCP_DONOTROUND.0 as u32
    };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_val as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner_val as *const _ as *const _,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(target_os = "windows")]
fn pick_folder_win32_async(owner_hwnd: isize, proxy: EventLoopProxy<UserEvent>) {
    std::thread::spawn(move || {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{
            FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
            FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        };

        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let should_uninit = hr.is_ok();
            let picked: Option<String> = (|| {
                let dialog: IFileOpenDialog =
                    CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
                let opts = dialog.GetOptions().ok()?;
                dialog
                    .SetOptions(opts | FOS_PICKFOLDERS | FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM)
                    .ok()?;
                dialog
                    .SetTitle(windows::core::w!("选择本地影视文件夹或 NAS 共享目录"))
                    .ok()?;
                dialog.Show(Some(HWND(owner_hwnd as *mut _))).ok()?;
                let item = dialog.GetResult().ok()?;
                let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
                let s = pwstr.to_string().ok();
                CoTaskMemFree(Some(pwstr.0 as *const _));
                s
            })();
            if should_uninit {
                CoUninitialize();
            }
            if let Some(path) = picked {
                let _ = proxy.send_event(UserEvent::FolderPicked(path));
            }
        }
    });
}

#[cfg(target_os = "windows")]
fn show_fatal_box(title: &str, msg: &str) {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    unsafe {
        let _ = MessageBoxW(None, &HSTRING::from(msg), &HSTRING::from(title), MB_OK | MB_ICONERROR);
    }
}

/// RAII daemon guard that auto-starts local `rqbit.exe` on Biro Desktop launch when enabled,
/// and terminates ONLY the child instance Biro itself spawned on clean window exit.
struct RqbitDaemonGuard {
    child: Option<std::process::Child>,
}

impl RqbitDaemonGuard {
    fn maybe_spawn(data_dir: &Path) -> Self {
        let cfg_path = data_dir.join("biro_hub_config.json");
        let Ok(raw) = std::fs::read_to_string(&cfg_path) else {
            return Self { child: None };
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return Self { child: None };
        };
        let enabled = val
            .pointer("/stremio_magnet/rqbit_enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !enabled {
            return Self { child: None };
        }
        let rqbit_url = val
            .pointer("/stremio_magnet/rqbit_url")
            .and_then(|v| v.as_str())
            .unwrap_or("http://127.0.0.1:3030");
        if !rqbit_url.contains("127.0.0.1") && !rqbit_url.contains("localhost") {
            return Self { child: None };
        }
        let listen_addr = rqbit_url
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .split('/')
            .next()
            .filter(|s| s.contains(':'))
            .unwrap_or("127.0.0.1:3030")
            .replace("localhost:", "127.0.0.1:");

        // Skip spawning if an external rqbit daemon is already listening on the configured port.
        if let Ok(sock_addr) = listen_addr.parse::<std::net::SocketAddr>() {
            if std::net::TcpStream::connect_timeout(
                &sock_addr,
                std::time::Duration::from_millis(250),
            )
            .is_ok()
            {
                return Self { child: None };
            }
        }

        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            candidates.push(PathBuf::from(&local_app).join("Biro").join("tools").join("rqbit.exe"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("tools").join("rqbit.exe"));
                candidates.push(dir.join("rqbit.exe"));
            }
        }
        let Some(bin) = candidates.into_iter().find(|p| p.is_file()) else {
            return Self { child: None };
        };

        let boot = load_bootstrap_storage_location();
        let cache_dir = if !boot.torrent_dir.trim().is_empty() {
            PathBuf::from(boot.torrent_dir.trim())
        } else {
            data_dir.join("torrents")
        };
        let _ = std::fs::create_dir_all(&cache_dir);

        let mut cmd = std::process::Command::new(&bin);
        cmd.arg("--http-api-listen-addr")
            .arg(&listen_addr)
            .arg("server")
            .arg("start")
            .arg("--disable-persistence")
            .arg(&cache_dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let child = cmd.spawn().ok();
        Self { child }
    }

    fn shutdown(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for RqbitDaemonGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn geometry_intersects_monitor(
    pos: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    monitor_pos: PhysicalPosition<i32>,
    monitor_size: PhysicalSize<u32>,
) -> bool {
    // Require a reachable 48x48 region, including the window's upper border.
    let left = i64::from(pos.x).max(i64::from(monitor_pos.x));
    let top = i64::from(pos.y).max(i64::from(monitor_pos.y));
    let right = (i64::from(pos.x) + i64::from(size.width))
        .min(i64::from(monitor_pos.x) + i64::from(monitor_size.width));
    let bottom = (i64::from(pos.y) + i64::from(size.height.min(48)))
        .min(i64::from(monitor_pos.y) + i64::from(monitor_size.height));
    right - left >= 48 && bottom - top >= i64::from(size.height.min(48))
}

/// Restore the exact pre-PiP geometry/pin state before hiding or reusing a player window.
fn restore_mini_pip_window(
    window: &Window,
    pinned: &mut bool,
    mini_pip: &mut bool,
    saved: &mut Option<SavedWindowGeom>,
) {
    if !*mini_pip {
        // Never resurrect a snapshot from a previous media session.
        *saved = None;
        return;
    }
    *mini_pip = false;
    if let Some(g) = saved.take() {
        *pinned = g.was_pinned;
        window.set_always_on_top(*pinned);
        let has_visible_corner = window.available_monitors().any(|monitor| {
            let p = monitor.position();
            let s = monitor.size();
            geometry_intersects_monitor(g.outer_pos, g.inner_size, p, s)
        });
        if has_visible_corner {
            window.set_inner_size(g.inner_size);
            window.set_outer_position(g.outer_pos);
        } else if let Some(monitor) = window.current_monitor().or_else(|| window.primary_monitor()) {
            // The original monitor may have been disconnected while the player was in mini mode.
            let size = monitor.size();
            let p = monitor.position();
            let fit = PhysicalSize::new(g.inner_size.width.min(size.width), g.inner_size.height.min(size.height));
            window.set_inner_size(fit);
            window.set_outer_position(PhysicalPosition::new(
                p.x.saturating_add((size.width.saturating_sub(fit.width) / 2) as i32),
                p.y.saturating_add((size.height.saturating_sub(fit.height) / 2) as i32),
            ));
        } else {
            window.set_inner_size(g.inner_size);
        }
        if g.was_maximized {
            window.set_maximized(true);
        }
    } else {
        *pinned = false;
        window.set_always_on_top(false);
        window.set_inner_size(LogicalSize::new(1280.0, 720.0));
    }
}

fn push_window_state(
    webview: &wry::WebView,
    maximized: bool,
    pinned: bool,
    fullscreen: bool,
    mini_pip: bool,
) {
    let js = format!(
        "window.__biroScheduleDesktopSnapshot?.(); window.__cinemaDesktopEvent && window.__cinemaDesktopEvent({{type:'window_state',maximized:{maximized},pinned:{pinned},fullscreen:{fullscreen},mini_pip:{mini_pip}}});"
    );
    let _ = webview.evaluate_script(&js);
}

fn push_native_host_state(webview: &wry::WebView, info: &NativeHostInfo) {
    if let Ok(payload) = serde_json::to_string(info) {
        let js = format!(
            "window.__BIRO_NATIVE_HOST__ = {payload}; window.__cinemaDesktopEvent && window.__cinemaDesktopEvent({{type:'native_host_state',host:{payload}}});"
        );
        let _ = webview.evaluate_script(&js);
    }
}

fn push_play_payload(webview: &wry::WebView, payload_json: &str) {
    let js = format!(
        "window.__cinemaDesktopEvent && window.__cinemaDesktopEvent({{type:'play_in_window',payload:{payload_json}}});"
    );
    let _ = webview.evaluate_script(&js);
}

fn push_main_event(webview: &wry::WebView, evt_type: &str) {
    let js = format!(
        "window.__cinemaDesktopEvent && window.__cinemaDesktopEvent({{type:'{evt_type}'}});"
    );
    let _ = webview.evaluate_script(&js);
}

fn build_player_window(
    event_loop: &tao::event_loop::EventLoopWindowTarget<UserEvent>,
    web_context: &mut WebContext,
    app_url: &str,
    proxy: EventLoopProxy<UserEvent>,
    main_pos: Option<PhysicalPosition<i32>>,
) -> Result<(Window, NativeVideoHost, wry::WebView), String> {
    let mut wb = WindowBuilder::new()
        .with_title("Biro 播放器")
        .with_inner_size(LogicalSize::new(1280.0, 720.0))
        .with_min_inner_size(LogicalSize::new(420.0, 260.0))
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(true)
        .with_visible(false);
    if let Some(icon) = load_window_icon() {
        wb = wb.with_window_icon(Some(icon));
    }
    #[cfg(target_os = "windows")]
    {
        wb = wb
            .with_undecorated_shadow(false)
            .with_no_redirection_bitmap(true);
    }
    let pwin = wb
        .build(event_loop)
        .map_err(|e| format!("failed to build player window: {e}"))?;
    if let Some(mp) = main_pos {
        pwin.set_outer_position(PhysicalPosition::new(mp.x + 48, mp.y + 42));
    } else if let Some(mon) = pwin.current_monitor().or_else(|| pwin.primary_monitor()) {
        let mp = mon.position();
        let ms = mon.size();
        let ws = pwin.outer_size();
        let x = mp.x + ((ms.width as i32 - ws.width as i32) / 2).max(0);
        let y = mp.y + ((ms.height as i32 - ws.height as i32) / 2).max(0);
        pwin.set_outer_position(PhysicalPosition::new(x, y));
    }
    #[cfg(target_os = "windows")]
    apply_dwm_chrome(&pwin, true, true);

    #[cfg(target_os = "windows")]
    let phost = NativeVideoHost::attach(pwin.hwnd());
    #[cfg(not(target_os = "windows"))]
    let phost = NativeVideoHost::attach(0);
    let host_json = serde_json::to_string(&phost.info()).unwrap_or_else(|_| {
        "{\"supported\":false,\"mode\":\"unavailable\",\"wid\":0,\"dcomp_active\":false,\"active\":false}".to_string()
    });
    let init_script = format!(
        "window.__CINEMA_DESKTOP__ = true; window.__BIRO_PLAYER_WINDOW__ = true; window.__BIRO_NATIVE_HOST__ = {host_json}; window.__BIRO_PLATFORM_KIND__ = '{}';",
        std::env::consts::OS,
    );
    let player_url = format!("{app_url}?mode=player");
    let player_origin = app_url.trim_end_matches('/').to_string();
    let mut builder = WebViewBuilder::new_with_web_context(web_context)
        .with_url(&player_url)
        .with_transparent(true)
        .with_autoplay(true)
        .with_clipboard(true)
        .with_devtools(cfg!(debug_assertions))
        .with_initialization_script(&init_script)
        .with_new_window_req_handler(|url, _features| {
            open_external_url_os(&url);
            NewWindowResponse::Deny
        })
        .with_navigation_handler(move |url| {
            if is_local_app_navigation(&url, &player_origin) {
                return true;
            }
            open_external_url_os(&url);
            false
        })
        .with_ipc_handler(move |req| {
            let _ = proxy.send_event(UserEvent::Ipc {
                is_player: true,
                raw: req.body().to_string(),
            });
        });
    #[cfg(target_os = "windows")]
    {
        builder = builder
            .with_theme(WryTheme::Dark)
            .with_browser_accelerator_keys(false)
            .with_additional_browser_args(
                "--autoplay-policy=no-user-gesture-required \
                 --disable-features=msWebOOUI,msPdfOOUI \
                 --enable-accelerated-video-decode \
                 --enable-gpu-rasterization \
                 --enable-zero-copy \
                 --enable-features=PlatformHEVCDecoderSupport,MediaFoundationClearPlayback,D3D11VideoDecoderIgnoreWorkarounds",
            );
    }
    let pwv = builder
        .build(&pwin)
        .map_err(|e| format!("failed to build player WebView2: {e}"))?;
    Ok((pwin, phost, pwv))
}

#[allow(clippy::too_many_arguments)]
fn main() {
    tracing_subscriber::fmt()
        .with_env_filter("cinema_server=info,cinema_desktop=info,warn")
        .init();

    let data_dir = resolve_data_dir();
    let web_root = resolve_web_root();
    let webview_dir = resolve_webview_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    let _ = std::fs::create_dir_all(&webview_dir);
    sync_bundled_shaders(&data_dir);
    let mut rqbit_guard = RqbitDaemonGuard::maybe_spawn(&data_dir);

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(4)
        .build()
        .expect("failed to start Tokio runtime");

    let (bound_addr, _server_handle) = match rt.block_on(async {
        // Prefer a stable loopback port so WebView2 localStorage origin never resets across restarts/updates.
        match cinema_server::start_embedded_server(
            data_dir.clone(),
            web_root.clone(),
            18789,
            "windows-desktop-app",
        )
        .await
        {
            Ok(res) => Ok(res),
            Err(_) => {
                cinema_server::start_embedded_server(
                    data_dir,
                    web_root.clone(),
                    0,
                    "windows-desktop-app",
                )
                .await
            }
        }
    }) {
        Ok(res) => res,
        Err(err) => {
            #[cfg(target_os = "windows")]
            show_fatal_box("Biro 启动失败", &format!("无法启动本地影院核心服务：\n{err}"));
            eprintln!("Fatal startup error: {err}");
            return;
        }
    };

    let app_url = format!("http://{bound_addr}/");

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let mut wb = WindowBuilder::new()
        .with_title("Biro")
        .with_inner_size(LogicalSize::new(1360.0, 840.0))
        .with_min_inner_size(LogicalSize::new(420.0, 260.0))
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(true)
        .with_visible(false);

    if let Some(icon) = load_window_icon() {
        wb = wb.with_window_icon(Some(icon));
    }

    #[cfg(target_os = "windows")]
    {
        // Per wry/tao Windows transparent-window requirement: build with undecorated shadow OFF
        // and WS_EX_NOREDIRECTIONBITMAP ON so no opaque/white/garbled GDI redirection bitmap
        // can ever occlude HWND_VIDEO (mpv) behind transparent WebView2 DirectComposition.
        wb = wb
            .with_undecorated_shadow(false)
            .with_no_redirection_bitmap(true);
    }

    let window = wb.build(&event_loop).expect("failed to build Windows window");

    // Center window gracefully on primary monitor before showing
    if let Some(monitor) = window.current_monitor().or_else(|| window.primary_monitor()) {
        let mon_pos = monitor.position();
        let mon_size = monitor.size();
        let win_size = window.outer_size();
        let x = mon_pos.x + ((mon_size.width as i32 - win_size.width as i32) / 2).max(0);
        let y = mon_pos.y + ((mon_size.height as i32 - win_size.height as i32) / 2).max(0);
        window.set_outer_position(PhysicalPosition::new(x, y));
    }

    #[cfg(target_os = "windows")]
    apply_dwm_chrome(&window, true, true);

    #[cfg(target_os = "windows")]
    let native_host = NativeVideoHost::attach(window.hwnd());
    #[cfg(not(target_os = "windows"))]
    let native_host = NativeVideoHost::attach(0);
    let initial_host_json = serde_json::to_string(&native_host.info()).unwrap_or_else(|_| {
        "{\"supported\":false,\"mode\":\"unavailable\",\"wid\":0,\"dcomp_active\":false,\"active\":false}".to_string()
    });
    let init_script = format!(
        "window.__CINEMA_DESKTOP__ = true; window.__BIRO_SUPPORTS_AUTO_CLOUD_AUTH__ = true; window.__BIRO_NATIVE_HOST__ = {initial_host_json}; window.__BIRO_PLATFORM_KIND__ = '{}';",
        std::env::consts::OS,
    );

    let auth_webview_dir = webview_dir.join("cloud-auth");
    let _ = std::fs::create_dir_all(&auth_webview_dir);
    let mut auth_web_context = WebContext::new(Some(auth_webview_dir));
    let mut web_context = WebContext::new(Some(webview_dir));
    let ipc_proxy = proxy.clone();
    let main_origin = app_url.trim_end_matches('/').to_string();

    let mut builder = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_url(&app_url)
        .with_transparent(true)
        .with_autoplay(true)
        .with_clipboard(true)
        .with_devtools(cfg!(debug_assertions))
        .with_initialization_script(&init_script)
        .with_new_window_req_handler(|url, _features| {
            open_external_url_os(&url);
            NewWindowResponse::Deny
        })
        .with_navigation_handler(move |url| {
            if is_local_app_navigation(&url, &main_origin) {
                return true;
            }
            open_external_url_os(&url);
            false
        })
        .with_ipc_handler(move |req| {
            let _ = ipc_proxy.send_event(UserEvent::Ipc {
                is_player: false,
                raw: req.body().to_string(),
            });
        });

    #[cfg(target_os = "windows")]
    {
        builder = builder
            .with_theme(WryTheme::Dark)
            .with_browser_accelerator_keys(false)
            .with_additional_browser_args(
                "--autoplay-policy=no-user-gesture-required \
                 --disable-features=msWebOOUI,msPdfOOUI \
                 --enable-accelerated-video-decode \
                 --enable-gpu-rasterization \
                 --enable-zero-copy \
                 --enable-features=PlatformHEVCDecoderSupport,MediaFoundationClearPlayback,D3D11VideoDecoderIgnoreWorkarounds",
            );
    }

    let webview = match builder.build(&window) {
        Ok(wv) => wv,
        Err(err) => {
            #[cfg(target_os = "windows")]
            show_fatal_box(
                "Biro 需要 Microsoft Edge WebView2",
                &format!("初始化渲染引擎失败：{err}\n请确保系统已安装 Microsoft Edge WebView2 Runtime。"),
            );
            eprintln!("WebView2 build error: {err}");
            return;
        }
    };

    window.set_visible(true);
    let _ = window.set_focus();

    let mut is_dark = true;
    let mut is_pinned = false;
    let mut is_fullscreen = false;
    let mut is_mini_pip = false;
    let mut saved_geom: Option<SavedWindowGeom> = None;

    // Independent reusable Player Window (keeps main window strictly on the movie detail page!)
    let mut player_win_state: Option<(Window, NativeVideoHost, wry::WebView)> = None;
    let mut auth_win_state: Option<(String, Window, wry::WebView)> = None;
    let mut p_ready = false;
    let mut p_pending_payload: Option<String> = None;
    let mut p_pinned = false;
    let mut p_fullscreen = false;
    let mut p_mini_pip = false;
    let mut p_saved_geom: Option<SavedWindowGeom> = None;
    let app_url_player = app_url.clone();
    let player_proxy = proxy.clone();

    event_loop.run(move |event, elwt, control_flow| {
        *control_flow = ControlFlow::Wait;

        let is_player_win_id = |id: tao::window::WindowId| -> bool {
            player_win_state
                .as_ref()
                .map(|(pw, _, _)| pw.id() == id)
                .unwrap_or(false)
        };
        let is_auth_win_id = |id: tao::window::WindowId| -> bool {
            auth_win_state
                .as_ref()
                .map(|(_, aw, _)| aw.id() == id)
                .unwrap_or(false)
        };

        match event {
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if is_auth_win_id(window_id) {
                    auth_win_state = None;
                    let _ = window.set_focus();
                } else if is_player_win_id(window_id) {
                    cinema_server::stop_native_mpv();
                    if let Some((pw, ph, pwv)) = player_win_state.as_ref() {
                        let _ = ph.exit_video();
                        let _ = pwv.evaluate_script(
                            "window.__cinemaDesktopEvent && window.__cinemaDesktopEvent({type:'host_closing_player'});",
                        );
                        if p_fullscreen {
                            p_fullscreen = false;
                            pw.set_fullscreen(None);
                        }
                        restore_mini_pip_window(pw, &mut p_pinned, &mut p_mini_pip, &mut p_saved_geom);
                        pw.set_visible(false);
                        push_window_state(pwv, pw.is_maximized(), p_pinned, p_fullscreen, p_mini_pip);
                        platform_runtime::publish(pw, pwv, p_mini_pip);
                    }
                    push_main_event(&webview, "player_window_closed");
                } else {
                    cinema_server::stop_native_mpv();
                    if let Some((_, ph, _)) = player_win_state.take() {
                        ph.destroy();
                    }
                    native_host.destroy();
                    rqbit_guard.shutdown();
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::LoopDestroyed => {
                cinema_server::stop_native_mpv();
                if let Some((_, ph, _)) = player_win_state.take() {
                    ph.destroy();
                }
                native_host.destroy();
                rqbit_guard.shutdown();
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Focused(_),
                ..
            } => {
                // Don't depend on throttled JS timers to announce that a minimized window was restored.
                if is_player_win_id(window_id) {
                    if let Some((pw, _, pwv)) = player_win_state.as_ref() {
                        platform_runtime::publish(pw, pwv, p_mini_pip);
                    }
                } else {
                    platform_runtime::publish(&window, &webview, is_mini_pip);
                }
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. },
                ..
            } => {
                let target = if is_player_win_id(window_id) {
                    player_win_state.as_ref().map(|(_, _, wv)| wv)
                } else { Some(&webview) };
                if let Some(wv) = target { let _ = wv.evaluate_script("window.__biroScheduleDesktopSnapshot?.()"); }
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Resized(_),
                ..
            } => {
                if is_player_win_id(window_id) {
                    if let Some((pw, ph, pwv)) = player_win_state.as_ref() {
                        let max = pw.is_maximized();
                        let rounded = !max && !p_fullscreen;
                        #[cfg(target_os = "windows")]
                        apply_dwm_chrome(pw, is_dark, rounded);
                        ph.set_rounded(rounded);
                        ph.sync_geometry();
                        push_window_state(pwv, max, p_pinned, p_fullscreen, p_mini_pip);
                    }
                } else {
                    let max = window.is_maximized();
                    let rounded = !max && !is_fullscreen;
                    #[cfg(target_os = "windows")]
                    apply_dwm_chrome(&window, is_dark, rounded);
                    native_host.set_rounded(rounded);
                    native_host.sync_geometry();
                    push_window_state(&webview, max, is_pinned, is_fullscreen, is_mini_pip);
                }
            }
            Event::UserEvent(UserEvent::FolderPicked(path)) => {
                if let Ok(json_path) = serde_json::to_string(&path) {
                    let js = format!(
                        "window.__cinemaDesktopEvent && window.__cinemaDesktopEvent({{type:'folder_picked',path:{json_path}}});"
                    );
                    let _ = webview.evaluate_script(&js);
                }
            }
            Event::UserEvent(UserEvent::CloudAuthProbe { provider, token, force }) => {
                let captured = if let Some((active_prov, _, awv)) = auth_win_state.as_ref() {
                    let prov = if provider.is_empty() { active_prov.as_str() } else { provider.as_str() };
                    let domains = cloud_auth_provider_spec(prov).map(|(_, _, d)| d).unwrap_or(&[]);
                    let mut pairs: Vec<(String, String)> = Vec::new();
                    if let Ok(cookies) = awv.cookies() {
                        for c in cookies {
                            let dom = c.domain().unwrap_or("").trim_start_matches('.').to_ascii_lowercase();
                            if domains.iter().any(|d| dom == *d || dom.ends_with(&format!(".{d}"))) {
                                let name = c.name().to_string();
                                let val = c.value().to_string();
                                if let Some(slot) = pairs.iter_mut().find(|(k, _)| k == &name) {
                                    slot.1 = val;
                                } else {
                                    pairs.push((name, val));
                                }
                            }
                        }
                    }
                    let cookie_header = pairs
                        .into_iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join("; ");
                    extract_cloud_auth_credential(prov, &cookie_header, &token, force)
                        .map(|cred| (prov.to_string(), cred))
                } else {
                    None
                };
                if let Some((prov, cred)) = captured {
                    auth_win_state = None;
                    let _ = window.set_focus();
                    let p_json = serde_json::to_string(&prov).unwrap_or_else(|_| "\"\"".into());
                    let c_json = serde_json::to_string(&cred).unwrap_or_else(|_| "\"\"".into());
                    let js = format!(
                        "window.__biroCloudAuthCaptured && window.__biroCloudAuthCaptured({p_json}, {c_json});"
                    );
                    let _ = webview.evaluate_script(&js);
                }
            }
            Event::UserEvent(UserEvent::Ipc { is_player, raw }) => {
                let Ok(msg) = serde_json::from_str::<IpcMessage>(&raw) else {
                    return;
                };
                if msg.cmd == "cloud_auth_login" {
                    let prov = msg.provider.unwrap_or_default().trim().to_ascii_lowercase();
                    auth_win_state = None;
                    match build_cloud_auth_window(
                        elwt,
                        &mut auth_web_context,
                        &prov,
                        player_proxy.clone(),
                        window.outer_position().ok(),
                    ) {
                        Ok((awin, awv)) => {
                            let _ = awin.set_focus();
                            auth_win_state = Some((prov, awin, awv));
                        }
                        Err(err) => {
                            let e_json = serde_json::to_string(&err).unwrap_or_else(|_| "\"打开登录窗口失败\"".into());
                            let _ = webview.evaluate_script(&format!(
                                "window.dispatchEvent(new CustomEvent('biro-toast',{{detail:{e_json}}}));"
                            ));
                        }
                    }
                    return;
                }
                if msg.cmd == "open_player_window" {
                    let payload = msg.payload.unwrap_or_else(|| "{}".into());
                    if player_win_state.is_none() {
                        match build_player_window(
                            elwt,
                            &mut web_context,
                            &app_url_player,
                            player_proxy.clone(),
                            window.outer_position().ok(),
                        ) {
                            Ok(triple) => {
                                p_ready = false;
                                player_win_state = Some(triple);
                            }
                            Err(err) => {
                                eprintln!("open_player_window error: {err}");
                                return;
                            }
                        }
                    }
                    if let Some((pw, ph, pwv)) = player_win_state.as_ref() {
                        if p_ready {
                            push_play_payload(pwv, &payload);
                            pw.set_minimized(false);
                            pw.set_visible(true);
                            platform_runtime::publish(pw, pwv, p_mini_pip);
                            let _ = pw.set_focus();
                            let _ = pwv.focus();
                            ph.sync_geometry();
                        } else {
                            // Keep cold-starting player window hidden until `player_window_ready` fires
                            // so WebView2 never flashes unstyled/main-page frames before player mode mounts.
                            p_pending_payload = Some(payload);
                        }
                    }
                    return;
                }
                if msg.cmd == "player_window_ready" && is_player {
                    p_ready = true;
                    if let (Some(payload), Some((pw, ph, pwv))) =
                        (p_pending_payload.take(), player_win_state.as_ref())
                    {
                        push_play_payload(pwv, &payload);
                        pw.set_minimized(false);
                        pw.set_visible(true);
                        platform_runtime::publish(pw, pwv, p_mini_pip);
                        let _ = pw.set_focus();
                        let _ = pwv.focus();
                        ph.sync_geometry();
                    }
                    return;
                }
                if msg.cmd == "open_external_url" {
                    if let Some(target) = msg.url.as_deref().or(msg.payload.as_deref()) {
                        open_external_url_os(target);
                    }
                    return;
                }
                if msg.cmd == "open_packs_in_main" {
                    let _ = window.set_minimized(false);
                    let _ = window.set_focus();
                    push_main_event(&webview, "open_packs");
                    return;
                }
                if msg.cmd == "open_search_in_main" {
                    window.set_minimized(false);
                    let _ = window.set_focus();
                    let q = msg.payload.unwrap_or_default();
                    let q_json = serde_json::to_string(&q).unwrap_or_else(|_| "\"\"".to_string());
                    let js = format!(
                        "window.__cinemaDesktopEvent && window.__cinemaDesktopEvent({{type:'open_search',query:{q_json}}});"
                    );
                    let _ = webview.evaluate_script(&js);
                    return;
                }
                if msg.cmd == "close_player_window" {
                    cinema_server::stop_native_mpv();
                    if let Some((pw, ph, pwv)) = player_win_state.as_ref() {
                        let _ = ph.exit_video();
                        if p_fullscreen {
                            p_fullscreen = false;
                            pw.set_fullscreen(None);
                        }
                        restore_mini_pip_window(pw, &mut p_pinned, &mut p_mini_pip, &mut p_saved_geom);
                        pw.set_visible(false);
                        push_window_state(pwv, pw.is_maximized(), p_pinned, p_fullscreen, p_mini_pip);
                        platform_runtime::publish(pw, pwv, p_mini_pip);
                    }
                    push_main_event(&webview, "player_window_closed");
                    return;
                }

                // Route all window-control & native-video IPC commands to the exact window that sent them.
                let (tw, th, twv, t_pinned, t_fs, t_pip, t_saved) = if is_player {
                    let Some((pw, ph, pwv)) = player_win_state.as_ref() else {
                        return;
                    };
                    (
                        pw,
                        ph,
                        pwv,
                        &mut p_pinned,
                        &mut p_fullscreen,
                        &mut p_mini_pip,
                        &mut p_saved_geom,
                    )
                } else {
                    (
                        &window,
                        &native_host,
                        &webview,
                        &mut is_pinned,
                        &mut is_fullscreen,
                        &mut is_mini_pip,
                        &mut saved_geom,
                    )
                };

                match msg.cmd.as_str() {
                    "platform_snapshot" => platform_runtime::publish(tw, twv, *t_pip),
                    "drag" => {
                        let _ = tw.drag_window();
                    }
                    "minimize" => {
                        tw.set_minimized(true);
                        platform_runtime::publish(tw, twv, *t_pip);
                    }
                    "maximize" => {
                        if *t_fs {
                            *t_fs = false;
                            tw.set_fullscreen(None);
                        } else if *t_pip {
                            restore_mini_pip_window(tw, t_pinned, t_pip, t_saved);
                        } else {
                            tw.set_maximized(!tw.is_maximized());
                        }
                        let max = tw.is_maximized();
                        let rounded = !max && !*t_fs;
                        #[cfg(target_os = "windows")]
                        apply_dwm_chrome(tw, is_dark, rounded);
                        th.set_rounded(rounded);
                        th.sync_geometry();
                        push_window_state(twv, max, *t_pinned, *t_fs, *t_pip);
                    }
                    "close" => {
                        if is_player {
                            cinema_server::stop_native_mpv();
                            let _ = th.exit_video();
                            if *t_fs {
                                *t_fs = false;
                                tw.set_fullscreen(None);
                            }
                            restore_mini_pip_window(tw, t_pinned, t_pip, t_saved);
                            tw.set_visible(false);
                            push_window_state(twv, tw.is_maximized(), *t_pinned, *t_fs, *t_pip);
                            platform_runtime::publish(tw, twv, *t_pip);
                            push_main_event(&webview, "player_window_closed");
                        } else {
                            cinema_server::stop_native_mpv();
                            if let Some((_, ph, _)) = player_win_state.take() {
                                ph.destroy();
                            }
                            native_host.destroy();
                            rqbit_guard.shutdown();
                            *control_flow = ControlFlow::Exit;
                        }
                    }
                    "toggle_pin" => {
                        *t_pinned = !*t_pinned;
                        tw.set_always_on_top(*t_pinned);
                        th.sync_geometry();
                        push_window_state(twv, tw.is_maximized(), *t_pinned, *t_fs, *t_pip);
                    }
                    "set_fullscreen" => {
                        let want = msg.enabled.unwrap_or(!*t_fs);
                        if want && *t_pip {
                            restore_mini_pip_window(tw, t_pinned, t_pip, t_saved);
                        }
                        *t_fs = want;
                        if want {
                            tw.set_fullscreen(Some(Fullscreen::Borderless(None)));
                        } else {
                            tw.set_fullscreen(None);
                        }
                        let rounded = !tw.is_maximized() && !*t_fs;
                        #[cfg(target_os = "windows")]
                        apply_dwm_chrome(tw, is_dark, rounded);
                        th.set_rounded(rounded);
                        th.sync_geometry();
                        push_window_state(twv, tw.is_maximized(), *t_pinned, *t_fs, *t_pip);
                    }
                    "enter_mini_pip" => {
                        if !*t_pip {
                            let was_max = tw.is_maximized();
                            let outer_pos = tw
                                .outer_position()
                                .unwrap_or(PhysicalPosition::new(80, 60));
                            let inner_size = tw.inner_size();
                            *t_saved = Some(SavedWindowGeom {
                                outer_pos,
                                inner_size,
                                was_maximized: was_max,
                                was_pinned: *t_pinned,
                            });
                            if *t_fs {
                                *t_fs = false;
                                tw.set_fullscreen(None);
                            }
                            if was_max {
                                tw.set_maximized(false);
                            }
                            *t_pip = true;
                            *t_pinned = true;
                            tw.set_always_on_top(true);
                            tw.set_inner_size(LogicalSize::new(520.0, 294.0));
                            if let Some(mon) = tw.current_monitor().or_else(|| tw.primary_monitor()) {
                                let sf = mon.scale_factor();
                                let mp = mon.position();
                                let ms = mon.size();
                                let pw = (520.0 * sf) as i32;
                                let ph = (294.0 * sf) as i32;
                                let margin = (24.0 * sf) as i32;
                                let taskbar = (52.0 * sf) as i32;
                                let x = mp.x + ms.width as i32 - pw - margin;
                                let y = mp.y + ms.height as i32 - ph - taskbar;
                                tw.set_outer_position(PhysicalPosition::new(x, y));
                            }
                            #[cfg(target_os = "windows")]
                            apply_dwm_chrome(tw, is_dark, true);
                            th.set_rounded(true);
                            th.sync_geometry();
                            push_window_state(twv, false, *t_pinned, false, true);
                        }
                    }
                    "exit_mini_pip" => {
                        if *t_pip {
                            restore_mini_pip_window(tw, t_pinned, t_pip, t_saved);
                            let max = tw.is_maximized();
                            #[cfg(target_os = "windows")]
                            apply_dwm_chrome(tw, is_dark, !max);
                            th.set_rounded(!max);
                            th.sync_geometry();
                            push_window_state(twv, max, *t_pinned, *t_fs, false);
                        }
                    }
                    "sync_theme" => {
                        is_dark = msg.theme.as_deref() != Some("light");
                        let rounded = !tw.is_maximized() && !*t_fs;
                        #[cfg(target_os = "windows")]
                        apply_dwm_chrome(tw, is_dark, rounded);
                        th.set_rounded(rounded);
                    }
                    "query_native_host" => {
                        let info = th.info();
                        push_native_host_state(twv, &info);
                    }
                    "enter_native_video" => {
                        let info = th.enter_video();
                        if info.supported && info.active {
                            let rounded = !tw.is_maximized() && !*t_fs;
                            th.set_rounded(rounded);
                        }
                        push_native_host_state(twv, &info);
                    }
                    "exit_native_video" => {
                        let info = th.exit_video();
                        push_native_host_state(twv, &info);
                    }
                    "pick_folder" => {
                        #[cfg(target_os = "windows")]
                        pick_folder_win32_async(window.hwnd(), proxy.clone());
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{is_allowed_external_url, is_local_app_navigation};

    #[test]
    fn external_url_whitelist_allows_http_https_only() {
        assert!(is_allowed_external_url("https://pan.quark.cn/"));
        assert!(is_allowed_external_url("http://127.0.0.1:5244/dav"));
        assert!(is_allowed_external_url("HTTPS://github.com/Bireo/Biro/releases"));
        assert!(!is_allowed_external_url(""));
        assert!(!is_allowed_external_url("file:///C:/Windows/System32/calc.exe"));
        assert!(!is_allowed_external_url("javascript:alert(1)"));
        assert!(!is_allowed_external_url("ms-msdt:/id"));
        assert!(!is_allowed_external_url("https://user:pass@evil.example/"));
        assert!(!is_allowed_external_url("https://pan.quark.cn/\r\nX-Inject: 1"));
    }

    #[test]
    fn local_app_navigation_matches_exact_origin_only() {
        let origin = "http://127.0.0.1:18789";
        assert!(is_local_app_navigation("http://127.0.0.1:18789/", origin));
        assert!(is_local_app_navigation("http://127.0.0.1:18789/?mode=player", origin));
        assert!(is_local_app_navigation("about:blank", origin));
        assert!(is_local_app_navigation("blob:http://127.0.0.1:18789/abc", origin));
        assert!(!is_local_app_navigation("http://127.0.0.1:187890/", origin));
        assert!(!is_local_app_navigation("https://pan.quark.cn/", origin));
    }
}
