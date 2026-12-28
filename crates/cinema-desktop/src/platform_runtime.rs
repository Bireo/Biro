use serde_json::{json, Value};
use tao::{monitor::MonitorHandle, window::Window};

#[cfg(target_os = "windows")]
fn refresh_hz(monitor: &MonitorHandle) -> Option<u32> {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
    // Tao's Windows MonitorHandle::name is MONITORINFOEXW.szDevice.
    let device: Vec<u16> = monitor.name()?.encode_utf16().chain(Some(0)).collect();
    let mut mode = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: the device buffer is NUL-terminated, and mode is an initialized, correctly sized out-param.
    if unsafe { EnumDisplaySettingsW(PCWSTR(device.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool()
        && (2..=2000).contains(&mode.dmDisplayFrequency) {
        Some(mode.dmDisplayFrequency)
    } else { None }
}
#[cfg(not(target_os = "windows"))]
fn refresh_hz(_: &MonitorHandle) -> Option<u32> { None }

#[cfg(target_os = "windows")]
fn low_power() -> Option<bool> {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: status is a valid writable SYSTEM_POWER_STATUS.
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    match status.SystemStatusFlag { 0 => Some(false), 1 => Some(true), _ => None }
}
#[cfg(not(target_os = "windows"))]
fn low_power() -> Option<bool> { None }

pub fn publish(window: &Window, webview: &wry::WebView, mini_pip: bool) {
    let display = window.current_monitor().map(|monitor| {
        let size = monitor.size();
        // Never substitute max supported refresh for the current display setting.
        json!({"widthPx":size.width,"heightPx":size.height,"refreshHz":refresh_hz(&monitor)})
    }).unwrap_or(Value::Null);
    let visible = window.is_visible() && !window.is_minimized();
    let snapshot = json!({"platform":std::env::consts::OS,
        "lifecycle":if visible {"active"} else {"background"},
        "lowPower":low_power(),"display":display,"pipSupported":true,"pipActive":mini_pip && visible});
    let _ = webview.evaluate_script(&format!(
        "window.__BIRO_PLATFORM_SNAPSHOT__={snapshot};window.dispatchEvent(new CustomEvent('biro-platform-snapshot',{{detail:window.__BIRO_PLATFORM_SNAPSHOT__}}));"
    ));
}
