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

use native_video_host::{NativeHostInfo, NativeVideoHost};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Fullscreen, Icon, Window, WindowBuilder};
use wry::{Theme as WryTheme, WebContext, WebViewBuilder};

#[cfg(target_os = "windows")]
use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
#[cfg(target_os = "windows")]
use wry::WebViewBuilderExtWindows;

#[derive(Debug)]
enum UserEvent {
    Ipc(String),
    FolderPicked(String),
}

#[derive(Debug, Deserialize)]
struct IpcMessage {
    cmd: String,
    #[serde(default)]
    theme: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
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

fn push_window_state(
    webview: &wry::WebView,
    maximized: bool,
    pinned: bool,
    fullscreen: bool,
    mini_pip: bool,
) {
    let js = format!(
        "window.__cinemaDesktopEvent && window.__cinemaDesktopEvent({{type:'window_state',maximized:{maximized},pinned:{pinned},fullscreen:{fullscreen},mini_pip:{mini_pip}}});"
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
        "{\"supported\":false,\"mode\":\"standalone\",\"wid\":0,\"dcomp_active\":false,\"active\":false}".to_string()
    });
    let init_script = format!(
        "window.__CINEMA_DESKTOP__ = true; window.__BIRO_NATIVE_HOST__ = {initial_host_json};"
    );

    let mut web_context = WebContext::new(Some(webview_dir));
    let ipc_proxy = proxy.clone();

    let mut builder = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_url(&app_url)
        .with_transparent(true)
        .with_autoplay(true)
        .with_clipboard(true)
        .with_devtools(cfg!(debug_assertions))
        .with_initialization_script(&init_script)
        .with_ipc_handler(move |req| {
            let _ = ipc_proxy.send_event(UserEvent::Ipc(req.body().to_string()));
        });

    #[cfg(target_os = "windows")]
    {
        builder = builder
            .with_theme(WryTheme::Dark)
            .with_browser_accelerator_keys(false)
            .with_additional_browser_args(
                "--autoplay-policy=no-user-gesture-required \
                 --disable-features=msWebOOUI,msPdfOOUI",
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

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                cinema_server::stop_native_mpv();
                native_host.destroy();
                rqbit_guard.shutdown();
                *control_flow = ControlFlow::Exit;
            }
            Event::LoopDestroyed => {
                cinema_server::stop_native_mpv();
                native_host.destroy();
                rqbit_guard.shutdown();
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(_),
                ..
            } => {
                let max = window.is_maximized();
                let rounded = !max && !is_fullscreen;
                #[cfg(target_os = "windows")]
                apply_dwm_chrome(&window, is_dark, rounded);
                native_host.set_rounded(rounded);
                native_host.sync_geometry();
                push_window_state(&webview, max, is_pinned, is_fullscreen, is_mini_pip);
            }
            Event::UserEvent(UserEvent::FolderPicked(path)) => {
                if let Ok(json_path) = serde_json::to_string(&path) {
                    let js = format!(
                        "window.__cinemaDesktopEvent && window.__cinemaDesktopEvent({{type:'folder_picked',path:{json_path}}});"
                    );
                    let _ = webview.evaluate_script(&js);
                }
            }
            Event::UserEvent(UserEvent::Ipc(raw)) => {
                let Ok(msg) = serde_json::from_str::<IpcMessage>(&raw) else {
                    return;
                };
                match msg.cmd.as_str() {
                    "drag" => {
                        let _ = window.drag_window();
                    }
                    "minimize" => {
                        window.set_minimized(true);
                    }
                    "maximize" => {
                        if is_fullscreen {
                            is_fullscreen = false;
                            window.set_fullscreen(None);
                        } else if is_mini_pip {
                            is_mini_pip = false;
                            if let Some(g) = saved_geom.take() {
                                is_pinned = g.was_pinned;
                                window.set_always_on_top(is_pinned);
                                window.set_inner_size(g.inner_size);
                                window.set_outer_position(g.outer_pos);
                                if g.was_maximized {
                                    window.set_maximized(true);
                                }
                            }
                        } else {
                            window.set_maximized(!window.is_maximized());
                        }
                        let max = window.is_maximized();
                        let rounded = !max && !is_fullscreen;
                        #[cfg(target_os = "windows")]
                        apply_dwm_chrome(&window, is_dark, rounded);
                        native_host.set_rounded(rounded);
                        native_host.sync_geometry();
                        push_window_state(&webview, max, is_pinned, is_fullscreen, is_mini_pip);
                    }
                    "close" => {
                        cinema_server::stop_native_mpv();
                        native_host.destroy();
                        rqbit_guard.shutdown();
                        *control_flow = ControlFlow::Exit;
                    }
                    "toggle_pin" => {
                        is_pinned = !is_pinned;
                        window.set_always_on_top(is_pinned);
                        native_host.sync_geometry();
                        push_window_state(
                            &webview,
                            window.is_maximized(),
                            is_pinned,
                            is_fullscreen,
                            is_mini_pip,
                        );
                    }
                    "set_fullscreen" => {
                        let want = msg.enabled.unwrap_or(!is_fullscreen);
                        is_fullscreen = want;
                        if want {
                            window.set_fullscreen(Some(Fullscreen::Borderless(None)));
                        } else {
                            window.set_fullscreen(None);
                        }
                        let rounded = !window.is_maximized() && !is_fullscreen;
                        #[cfg(target_os = "windows")]
                        apply_dwm_chrome(&window, is_dark, rounded);
                        native_host.set_rounded(rounded);
                        native_host.sync_geometry();
                        push_window_state(
                            &webview,
                            window.is_maximized(),
                            is_pinned,
                            is_fullscreen,
                            is_mini_pip,
                        );
                    }
                    "enter_mini_pip" => {
                        if !is_mini_pip {
                            let was_max = window.is_maximized();
                            let outer_pos = window
                                .outer_position()
                                .unwrap_or(PhysicalPosition::new(80, 60));
                            let inner_size = window.inner_size();
                            saved_geom = Some(SavedWindowGeom {
                                outer_pos,
                                inner_size,
                                was_maximized: was_max,
                                was_pinned: is_pinned,
                            });
                            if is_fullscreen {
                                is_fullscreen = false;
                                window.set_fullscreen(None);
                            }
                            if was_max {
                                window.set_maximized(false);
                            }
                            is_mini_pip = true;
                            is_pinned = true;
                            window.set_always_on_top(true);
                            window.set_inner_size(LogicalSize::new(520.0, 294.0));
                            if let Some(mon) = window.current_monitor().or_else(|| window.primary_monitor()) {
                                let sf = mon.scale_factor();
                                let mp = mon.position();
                                let ms = mon.size();
                                let pw = (520.0 * sf) as i32;
                                let ph = (294.0 * sf) as i32;
                                let margin = (24.0 * sf) as i32;
                                let taskbar = (52.0 * sf) as i32;
                                let x = mp.x + ms.width as i32 - pw - margin;
                                let y = mp.y + ms.height as i32 - ph - taskbar;
                                window.set_outer_position(PhysicalPosition::new(x, y));
                            }
                            #[cfg(target_os = "windows")]
                            apply_dwm_chrome(&window, is_dark, true);
                            native_host.set_rounded(true);
                            native_host.sync_geometry();
                            push_window_state(&webview, false, is_pinned, false, true);
                        }
                    }
                    "exit_mini_pip" => {
                        if is_mini_pip {
                            is_mini_pip = false;
                            if let Some(g) = saved_geom.take() {
                                is_pinned = g.was_pinned;
                                window.set_always_on_top(is_pinned);
                                window.set_inner_size(g.inner_size);
                                window.set_outer_position(g.outer_pos);
                                if g.was_maximized {
                                    window.set_maximized(true);
                                }
                            } else {
                                is_pinned = false;
                                window.set_always_on_top(false);
                                window.set_inner_size(LogicalSize::new(1360.0, 840.0));
                            }
                            let max = window.is_maximized();
                            #[cfg(target_os = "windows")]
                            apply_dwm_chrome(&window, is_dark, !max);
                            native_host.set_rounded(!max);
                            native_host.sync_geometry();
                            push_window_state(&webview, max, is_pinned, is_fullscreen, false);
                        }
                    }
                    "sync_theme" => {
                        is_dark = msg.theme.as_deref() != Some("light");
                        let rounded = !window.is_maximized() && !is_fullscreen;
                        #[cfg(target_os = "windows")]
                        apply_dwm_chrome(&window, is_dark, rounded);
                        native_host.set_rounded(rounded);
                    }
                    "query_native_host" => {
                        let info = native_host.info();
                        push_native_host_state(&webview, &info);
                    }
                    "enter_native_video" => {
                        let info = native_host.enter_video();
                        if info.supported && info.active {
                            let rounded = !window.is_maximized() && !is_fullscreen;
                            native_host.set_rounded(rounded);
                        }
                        push_native_host_state(&webview, &info);
                    }
                    "exit_native_video" => {
                        let info = native_host.exit_video();
                        push_native_host_state(&webview, &info);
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
