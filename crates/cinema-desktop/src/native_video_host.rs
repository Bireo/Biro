//! Hybrid Embedded Native Video Host (`native_video_host.rs`)
//!
//! Combines:
//! - **Scheme 2 (`dcomp-atomic`)**: DWM + DirectComposition (`IDCompositionDevice`) VSync-synced
//!   `BeginDeferWindowPos`/`DeferWindowPos`/`EndDeferWindowPos` + Win11 rounded-corner mirroring,
//!   locking a dedicated zero-input `HWND_VIDEO` (`mpv --wid`) pixel-tight beneath the transparent
//!   WebView2 `HWND_UI` so Biro renders 100% of its HUD, danmaku, popovers, and seek preview over
//!   zero-copy Vulkan/D3D11 hardware video with zero external window pop-out.
//! - **Scheme 1 (`owned-overlay`)**: Automatic fallback to standard Win32 `SetWindowPos` owned
//!   Z-order compositing when DirectComposition is unavailable (legacy Windows 10 / VM / driver).
//! - **Emergency Fallback (`standalone`)**: Clean degradation if DWM composition itself is disabled.

#[cfg(target_os = "windows")]
mod imp {
    use serde::Serialize;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::DirectComposition::{
        DCompositionCreateDevice, IDCompositionDevice,
    };
    use windows::Win32::Graphics::Dwm::{
        DwmFlush, DwmIsCompositionEnabled, DwmSetWindowAttribute, DWMWCP_DONOTROUND, DWMWCP_ROUND,
        DWMWA_WINDOW_CORNER_PREFERENCE,
    };
    use windows::Win32::Graphics::Gdi::{
        ClientToScreen, FillRect, GetMonitorInfoW, GetStockObject, MonitorFromWindow, RedrawWindow,
        BLACK_BRUSH, HBRUSH, HDC, MONITORINFO, MONITOR_DEFAULTTONEAREST, RDW_ERASE, RDW_INVALIDATE,
        RDW_UPDATENOW,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        BeginDeferWindowPos, CreateWindowExW, DefWindowProcW, DeferWindowPos, DestroyWindow,
        EndDeferWindowPos, GetClientRect, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindow,
        IsWindowVisible, IsZoomed, RegisterClassExW, SetWindowPos, ShowWindow, CS_HREDRAW,
        CS_VREDRAW, GWL_EXSTYLE, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTLEFT, HTRIGHT, HTTOP,
        HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, WM_ACTIVATE, WM_DISPLAYCHANGE, WM_DPICHANGED,
        WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_MOVE, WM_NCACTIVATE, WM_NCDESTROY, WM_NCHITTEST,
        WM_NCPAINT, WM_SHOWWINDOW, WM_SIZE, WM_WINDOWPOSCHANGED, WNDCLASSEXW, WS_CLIPCHILDREN,
        WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        WS_POPUP,
    };

    const SUBCLASS_ID: usize = 0xB180_0001;
    const VIDEO_CLASS_NAME: windows::core::PCWSTR = w!("BiroNativeVideoHostWnd");

    #[derive(Debug, Clone, Serialize)]
    pub struct NativeHostInfo {
        pub supported: bool,
        pub mode: String,
        pub wid: isize,
        pub dcomp_active: bool,
        pub active: bool,
    }

    struct HostInner {
        ui_hwnd: isize,
        video_hwnd: isize,
        dcomp_active: bool,
        active: AtomicBool,
        syncing: AtomicBool,
        destroyed: AtomicBool,
        subclass_reclaimed: AtomicBool,
        dcomp_device: Mutex<Option<IDCompositionDevice>>,
    }

    // SAFETY: Win32 HWND handles and IDCompositionDevice commit calls are synchronized to the
    // UI thread (event loop / subclass callback) or guarded by Mutex/Atomics.
    unsafe impl Send for HostInner {}
    unsafe impl Sync for HostInner {}

    impl HostInner {
        fn sync_geometry(&self, flush_vsync: bool) {
            if self.destroyed.load(Ordering::Acquire) || !self.active.load(Ordering::Acquire) {
                return;
            }
            if self.syncing.swap(true, Ordering::AcqRel) {
                return;
            }
            let ui = HWND(self.ui_hwnd as *mut _);
            let vid = HWND(self.video_hwnd as *mut _);
            unsafe {
                if !IsWindow(Some(ui)).as_bool() || !IsWindow(Some(vid)).as_bool() {
                    self.syncing.store(false, Ordering::Release);
                    return;
                }
                if IsIconic(ui).as_bool() || !IsWindowVisible(ui).as_bool() {
                    let _ = ShowWindow(vid, SW_HIDE);
                    self.syncing.store(false, Ordering::Release);
                    return;
                }
                let mut rc = RECT::default();
                if GetClientRect(ui, &mut rc).is_err() {
                    self.syncing.store(false, Ordering::Release);
                    return;
                }
                let mut tl = POINT {
                    x: rc.left,
                    y: rc.top,
                };
                let mut br = POINT {
                    x: rc.right,
                    y: rc.bottom,
                };
                if !ClientToScreen(ui, &mut tl).as_bool() || !ClientToScreen(ui, &mut br).as_bool()
                {
                    self.syncing.store(false, Ordering::Release);
                    return;
                }
                let w = (br.x - tl.x).max(0);
                let h = (br.y - tl.y).max(0);
                if w < 16 || h < 16 {
                    let _ = ShowWindow(vid, SW_HIDE);
                    self.syncing.store(false, Ordering::Release);
                    return;
                }

                // Keep HWND_VIDEO in the exact same topmost Z-order band as HWND_UI (for Pin / Mini-PiP)
                let ui_topmost = (GetWindowLongPtrW(ui, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
                let vid_topmost = (GetWindowLongPtrW(vid, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
                if ui_topmost != vid_topmost {
                    let band = if ui_topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
                    let _ = SetWindowPos(vid, Some(band), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
                }

                let was_hidden = !IsWindowVisible(vid).as_bool();
                let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
                if self.dcomp_active {
                    // Scheme 2 (dcomp-atomic): atomic Deferred Window Position immediately below HWND_UI
                    // + DirectComposition device commit + optional DwmFlush frame lock.
                    let mut deferred_ok = false;
                    if let Ok(hdwp) = BeginDeferWindowPos(1) {
                        if let Ok(hdwp2) =
                            DeferWindowPos(hdwp, vid, Some(ui), tl.x, tl.y, w, h, flags)
                        {
                            if EndDeferWindowPos(hdwp2).is_ok() {
                                deferred_ok = true;
                            }
                        }
                    }
                    if !deferred_ok {
                        // Automatic Scheme 1 fallback if BeginDeferWindowPos fails transiently
                        let _ = SetWindowPos(vid, Some(ui), tl.x, tl.y, w, h, flags);
                    }
                    if was_hidden {
                        let _ = RedrawWindow(
                            Some(vid),
                            None,
                            None,
                            RDW_ERASE | RDW_INVALIDATE | RDW_UPDATENOW,
                        );
                    }
                    if let Ok(guard) = self.dcomp_device.lock() {
                        if let Some(dev) = guard.as_ref() {
                            let _ = dev.Commit();
                        }
                    }
                    if flush_vsync {
                        let _ = DwmFlush();
                    }
                } else {
                    // Scheme 1 (owned-overlay): classic SetWindowPos Z-lock directly under HWND_UI
                    let _ = SetWindowPos(vid, Some(ui), tl.x, tl.y, w, h, flags);
                    if was_hidden {
                        let _ = RedrawWindow(
                            Some(vid),
                            None,
                            None,
                            RDW_ERASE | RDW_INVALIDATE | RDW_UPDATENOW,
                        );
                    }
                }
            }
            self.syncing.store(false, Ordering::Release);
        }

        fn hide_video(&self) {
            if self.destroyed.load(Ordering::Acquire) {
                return;
            }
            let vid = HWND(self.video_hwnd as *mut _);
            unsafe {
                if IsWindow(Some(vid)).as_bool() {
                    let _ = ShowWindow(vid, SW_HIDE);
                }
            }
        }

        fn set_rounded(&self, rounded: bool) {
            if self.destroyed.load(Ordering::Acquire) {
                return;
            }
            let vid = HWND(self.video_hwnd as *mut _);
            let corner_val: u32 = if rounded {
                DWMWCP_ROUND.0 as u32
            } else {
                DWMWCP_DONOTROUND.0 as u32
            };
            unsafe {
                if IsWindow(Some(vid)).as_bool() {
                    let _ = DwmSetWindowAttribute(
                        vid,
                        DWMWA_WINDOW_CORNER_PREFERENCE,
                        &corner_val as *const _ as *const _,
                        std::mem::size_of::<u32>() as u32,
                    );
                }
            }
        }
    }

    unsafe extern "system" fn video_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_ERASEBKGND {
            unsafe {
                let mut rc = RECT::default();
                if GetClientRect(hwnd, &mut rc).is_ok() {
                    let brush = HBRUSH(GetStockObject(BLACK_BRUSH).0);
                    let _ = FillRect(HDC(wparam.0 as *mut _), &rc, brush);
                }
                return LRESULT(1);
            }
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    unsafe extern "system" fn ui_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _uid_subclass: usize,
        dw_ref_data: usize,
    ) -> LRESULT {
        let state_ptr = dw_ref_data as *const HostInner;
        if msg == WM_NCDESTROY {
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(ui_subclass_proc), SUBCLASS_ID);
                if !state_ptr.is_null() {
                    let state = &*state_ptr;
                    state.destroyed.store(true, Ordering::Release);
                    cinema_server::unregister_native_video_host(state.video_hwnd as i64);
                    let vid = HWND(state.video_hwnd as *mut _);
                    if IsWindow(Some(vid)).as_bool() {
                        let _ = DestroyWindow(vid);
                    }
                    if !state.subclass_reclaimed.swap(true, Ordering::AcqRel) {
                        drop(Arc::from_raw(state_ptr));
                    }
                }
                return DefSubclassProc(hwnd, msg, wparam, lparam);
            }
        }

        // Clean 8-direction border resizing for frameless window (`with_undecorated_shadow(false)`),
        // skipping maximized and borderless-fullscreen states.
        if msg == WM_NCHITTEST {
            unsafe {
                if !IsZoomed(hwnd).as_bool() {
                    let mut rc = RECT::default();
                    if GetWindowRect(hwnd, &mut rc).is_ok() {
                        let mut is_fullscreen = false;
                        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        if !hmon.is_invalid() {
                            let mut mi = MONITORINFO {
                                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                                ..Default::default()
                            };
                            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                                let mon_w = mi.rcMonitor.right - mi.rcMonitor.left;
                                let mon_h = mi.rcMonitor.bottom - mi.rcMonitor.top;
                                let win_w = rc.right - rc.left;
                                let win_h = rc.bottom - rc.top;
                                if win_w >= mon_w && win_h >= mon_h {
                                    is_fullscreen = true;
                                }
                            }
                        }

                        if !is_fullscreen {
                            const BORDER: i32 = 6;
                            const CORNER: i32 = 12;
                            let x = (lparam.0 & 0xFFFF) as i16 as i32;
                            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;

                            let on_left = x >= rc.left && x < rc.left + BORDER;
                            let on_right = x <= rc.right && x >= rc.right - BORDER;
                            let on_top = y >= rc.top && y < rc.top + BORDER;
                            let on_bottom = y <= rc.bottom && y >= rc.bottom - BORDER;

                            if on_left || on_right || on_top || on_bottom {
                                let near_left = x >= rc.left && x < rc.left + CORNER;
                                let near_right = x <= rc.right && x >= rc.right - CORNER;
                                let near_top = y >= rc.top && y < rc.top + CORNER;
                                let near_bottom = y <= rc.bottom && y >= rc.bottom - CORNER;

                                if near_top && near_left {
                                    return LRESULT(HTTOPLEFT as isize);
                                }
                                if near_top && near_right {
                                    return LRESULT(HTTOPRIGHT as isize);
                                }
                                if near_bottom && near_left {
                                    return LRESULT(HTBOTTOMLEFT as isize);
                                }
                                if near_bottom && near_right {
                                    return LRESULT(HTBOTTOMRIGHT as isize);
                                }
                                if on_left {
                                    return LRESULT(HTLEFT as isize);
                                }
                                if on_right {
                                    return LRESULT(HTRIGHT as isize);
                                }
                                if on_top {
                                    return LRESULT(HTTOP as isize);
                                }
                                if on_bottom {
                                    return LRESULT(HTBOTTOM as isize);
                                }
                            }
                        }
                    }
                }
            }
        }

        // Strictly suppress native Win32 non-client titlebar/frame painting in every state
        // (windowed, maximized, fullscreen, focus/blur) so classic Windows caption bars never appear.
        if msg == WM_NCPAINT {
            return LRESULT(0);
        }
        if msg == WM_NCACTIVATE {
            return LRESULT(1);
        }

        if msg == WM_ERASEBKGND && !state_ptr.is_null() {
            let state = unsafe { &*state_ptr };
            if state.active.load(Ordering::Acquire) {
                return LRESULT(1);
            }
        }

        let res = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };

        if !state_ptr.is_null() {
            match msg {
                WM_WINDOWPOSCHANGED
                | WM_MOVE
                | WM_SIZE
                | WM_SHOWWINDOW
                | WM_ACTIVATE => {
                    let state = unsafe { &*state_ptr };
                    if state.active.load(Ordering::Acquire) {
                        state.sync_geometry(false);
                    }
                }
                WM_EXITSIZEMOVE | WM_DPICHANGED | WM_DISPLAYCHANGE => {
                    // Re-lock HWND_VIDEO to the new DPI-scaled physical client rect after monitor
                    // DPI/resolution transitions so WebView2 ROI coordinates match mpv osd-dimensions 1:1.
                    let state = unsafe { &*state_ptr };
                    if state.active.load(Ordering::Acquire) {
                        state.sync_geometry(true);
                    }
                }
                _ => {}
            }
        }

        res
    }

    pub struct NativeVideoHost {
        inner: Option<Arc<HostInner>>,
        mode: String,
    }

    impl NativeVideoHost {
        pub fn attach(ui_hwnd: isize) -> Self {
            unsafe {
                let dwm_ok = DwmIsCompositionEnabled()
                    .map(|b| b.as_bool())
                    .unwrap_or(false);
                if !dwm_ok || ui_hwnd == 0 {
                    tracing::warn!(
                        "DWM composition unavailable; using unified built-in player"
                    );
                    return Self {
                        inner: None,
                        mode: "unavailable".to_string(),
                    };
                }

                let hinst = GetModuleHandleW(None).unwrap_or_default();
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(video_wnd_proc),
                    hInstance: hinst.into(),
                    hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                    lpszClassName: VIDEO_CLASS_NAME,
                    ..Default::default()
                };
                // Ignore "class already exists" error on re-attach
                let _ = RegisterClassExW(&wc);

                let video_hwnd = match CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
                    VIDEO_CLASS_NAME,
                    w!("Biro Native Video Backdrop"),
                    WS_POPUP | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                    0,
                    0,
                    320,
                    180,
                    None,
                    None,
                    Some(hinst.into()),
                    None,
                ) {
                    Ok(h) => h,
                    Err(e) => {
                        tracing::warn!("Failed to create HWND_VIDEO backdrop: {e}");
                        return Self {
                            inner: None,
                            mode: "unavailable".to_string(),
                        };
                    }
                };

                // Probe Scheme 2 (DirectComposition) vs Scheme 1 (Owned Overlay)
                let dcomp_dev: Option<IDCompositionDevice> = DCompositionCreateDevice(None).ok();
                let dcomp_active = dcomp_dev.is_some();
                let mode = if dcomp_active {
                    "dcomp-atomic".to_string()
                } else {
                    "owned-overlay".to_string()
                };

                let inner = Arc::new(HostInner {
                    ui_hwnd,
                    video_hwnd: video_hwnd.0 as isize,
                    dcomp_active,
                    active: AtomicBool::new(false),
                    syncing: AtomicBool::new(false),
                    destroyed: AtomicBool::new(false),
                    subclass_reclaimed: AtomicBool::new(false),
                    dcomp_device: Mutex::new(dcomp_dev),
                });

                // Pass one strong Arc clone into Win32 subclass ref-data (reclaimed on WM_NCDESTROY)
                let raw_ref = Arc::into_raw(Arc::clone(&inner)) as usize;
                if !SetWindowSubclass(
                    HWND(ui_hwnd as *mut _),
                    Some(ui_subclass_proc),
                    SUBCLASS_ID,
                    raw_ref,
                )
                .as_bool()
                {
                    let _ = Arc::from_raw(raw_ref as *const HostInner);
                    let _ = DestroyWindow(video_hwnd);
                    tracing::warn!("SetWindowSubclass on HWND_UI failed; using unified built-in player");
                    return Self {
                        inner: None,
                        mode: "unavailable".to_string(),
                    };
                }

                if !cinema_server::register_native_video_host(inner.video_hwnd as i64) {
                    let _ = RemoveWindowSubclass(HWND(ui_hwnd as *mut _), Some(ui_subclass_proc), SUBCLASS_ID);
                    let _ = Arc::from_raw(raw_ref as *const HostInner);
                    let _ = DestroyWindow(video_hwnd);
                    return Self { inner: None, mode: "unavailable".to_string() };
                }
                inner.set_rounded(true);
                tracing::info!(
                    "NativeVideoHost initialized: mode={}, wid=0x{:X}",
                    mode,
                    inner.video_hwnd
                );

                Self {
                    inner: Some(inner),
                    mode,
                }
            }
        }

        pub fn info(&self) -> NativeHostInfo {
            match &self.inner {
                Some(inner) if !inner.destroyed.load(Ordering::Acquire) => NativeHostInfo {
                    supported: true,
                    mode: self.mode.clone(),
                    wid: inner.video_hwnd,
                    dcomp_active: inner.dcomp_active,
                    active: inner.active.load(Ordering::Acquire),
                },
                _ => NativeHostInfo {
                    supported: false,
                    mode: "unavailable".to_string(),
                    wid: 0,
                    dcomp_active: false,
                    active: false,
                },
            }
        }

        pub fn enter_video(&self) -> NativeHostInfo {
            if let Some(inner) = &self.inner {
                if !inner.destroyed.load(Ordering::Acquire) && cinema_server::activate_native_video_host(inner.video_hwnd as i64) {
                    inner.active.store(true, Ordering::Release);
                    inner.sync_geometry(true);
                }
            }
            self.info()
        }

        pub fn exit_video(&self) -> NativeHostInfo {
            if let Some(inner) = &self.inner {
                inner.active.store(false, Ordering::Release);
                cinema_server::deactivate_native_video_host(inner.video_hwnd as i64);
                inner.hide_video();
            }
            self.info()
        }

        pub fn sync_geometry(&self) {
            if let Some(inner) = &self.inner {
                inner.sync_geometry(false);
            }
        }

        /// Returns the current physical client dimensions `(width, height)` of `HWND_UI`,
        /// matching the exact coordinate basis of `HWND_VIDEO` and mpv `osd-dimensions`.
        #[allow(dead_code)]
        pub fn client_size(&self) -> Option<(i32, i32)> {
            let inner = self.inner.as_ref()?;
            if inner.destroyed.load(Ordering::Acquire) {
                return None;
            }
            let ui = HWND(inner.ui_hwnd as *mut _);
            unsafe {
                if !IsWindow(Some(ui)).as_bool() {
                    return None;
                }
                let mut rc = RECT::default();
                GetClientRect(ui, &mut rc).ok()?;
                let w = (rc.right - rc.left).max(0);
                let h = (rc.bottom - rc.top).max(0);
                if w > 0 && h > 0 {
                    Some((w, h))
                } else {
                    None
                }
            }
        }

        pub fn set_rounded(&self, rounded: bool) {
            if let Some(inner) = &self.inner {
                inner.set_rounded(rounded);
            }
        }

        pub fn destroy(&self) {
            if let Some(inner) = &self.inner {
                inner.active.store(false, Ordering::Release);
                if !inner.destroyed.swap(true, Ordering::AcqRel) {
                    cinema_server::unregister_native_video_host(inner.video_hwnd as i64);
                    unsafe {
                        let ui = HWND(inner.ui_hwnd as *mut _);
                        let vid = HWND(inner.video_hwnd as *mut _);
                        let removed =
                            RemoveWindowSubclass(ui, Some(ui_subclass_proc), SUBCLASS_ID)
                                .as_bool();
                        if removed && !inner.subclass_reclaimed.swap(true, Ordering::AcqRel) {
                            drop(Arc::from_raw(Arc::as_ptr(inner)));
                        }
                        if IsWindow(Some(vid)).as_bool() {
                            let _ = DestroyWindow(vid);
                        }
                    }
                    if let Ok(mut g) = inner.dcomp_device.lock() {
                        *g = None;
                    }
                }
            }
        }
    }

    impl Drop for NativeVideoHost {
        fn drop(&mut self) {
            self.destroy();
        }
    }
}

#[cfg(target_os = "windows")]
pub use imp::{NativeHostInfo, NativeVideoHost};

#[cfg(not(target_os = "windows"))]
mod stub {
    use serde::Serialize;

    #[derive(Debug, Clone, Serialize)]
    pub struct NativeHostInfo {
        pub supported: bool,
        pub mode: String,
        pub wid: isize,
        pub dcomp_active: bool,
        pub active: bool,
    }

    pub struct NativeVideoHost;

    impl NativeVideoHost {
        pub fn attach(_ui_hwnd: isize) -> Self {
            Self
        }
        pub fn info(&self) -> NativeHostInfo {
            NativeHostInfo {
                supported: false,
                mode: "unavailable".to_string(),
                wid: 0,
                dcomp_active: false,
                active: false,
            }
        }
        pub fn is_active(&self) -> bool {
            false
        }
        pub fn enter_video(&self) -> NativeHostInfo {
            self.info()
        }
        pub fn exit_video(&self) -> NativeHostInfo {
            self.info()
        }
        pub fn sync_geometry(&self) {}
        #[allow(dead_code)]
        pub fn client_size(&self) -> Option<(i32, i32)> {
            None
        }
        pub fn set_rounded(&self, _rounded: bool) {}
        pub fn destroy(&self) {}
    }
}

#[cfg(not(target_os = "windows"))]
pub use stub::{NativeHostInfo, NativeVideoHost};
