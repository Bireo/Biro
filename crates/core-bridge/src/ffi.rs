//! Safe, panic-shielded C-ABI FFI surface for Flutter (`dart:ffi`) across
//! Windows (`core_bridge.dll`), Android (`libcore_bridge.so`), and iOS (`DynamicLibrary.process()`).
//! Every returned `*mut c_char` must be released via `cinema_free_string`.

use crate::CinemaCore;
use core_domain::{
    EnhancementConfig, HardwareProfile, MediaKind, MediaSpecs, PlaybackTelemetry,
    VideoPurifyConfig, WatchProgress,
};
use serde::Serialize;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, OnceLock};

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
static CORE: OnceLock<Mutex<Option<CinemaCore>>> = OnceLock::new();

fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(4)
            .build()
            .expect("failed to initialize CinemaCore Tokio runtime")
    })
}

fn core_slot() -> &'static Mutex<Option<CinemaCore>> {
    CORE.get_or_init(|| Mutex::new(None))
}

#[derive(Serialize)]
struct FfiEnvelope<T: Serialize> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn into_c_json<T: Serialize>(res: Result<T, String>) -> *mut c_char {
    let payload = match res {
        Ok(data) => serde_json::to_string(&FfiEnvelope {
            ok: true,
            data: Some(data),
            error: None,
        }),
        Err(err) => serde_json::to_string(&FfiEnvelope::<serde_json::Value> {
            ok: false,
            data: None,
            error: Some(err),
        }),
    }
    .unwrap_or_else(|_| r#"{"ok":false,"error":"ffi serialization failed"}"#.to_string());

    // Strip any interior NUL defensively before building CString.
    let safe = payload.replace('\0', "");
    CString::new(safe)
        .unwrap_or_else(|_| CString::new(r#"{"ok":false,"error":"cstring error"}"#).unwrap())
        .into_raw()
}

unsafe fn read_c_str(ptr: *const c_char) -> Result<String, String> {
    if ptr.is_null() {
        return Err("null C string pointer".into());
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map(str::to_string)
        .map_err(|e| format!("invalid UTF-8: {e}"))
}

fn guarded<T: Serialize>(f: impl FnOnce() -> Result<T, String>) -> *mut c_char {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(res) => into_c_json(res),
        Err(_) => into_c_json::<serde_json::Value>(Err("Rust FFI panic caught safely".into())),
    }
}

fn with_core<T>(f: impl FnOnce(&CinemaCore) -> Result<T, String>) -> Result<T, String> {
    let guard = core_slot()
        .lock()
        .map_err(|_| "CinemaCore mutex poisoned".to_string())?;
    let core = guard
        .as_ref()
        .ok_or_else(|| "CinemaCore not initialized; call cinema_init first".to_string())?;
    f(core)
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        unsafe {
            let _ = CString::from_raw(ptr);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_init(
    data_dir: *const c_char,
    device_id: *const c_char,
) -> *mut c_char {
    guarded(|| {
        let dir = unsafe { read_c_str(data_dir)? };
        let dev = unsafe { read_c_str(device_id)? };
        let core = CinemaCore::init(&dir, dev).map_err(|e| e.to_string())?;
        let profile = core.hardware_profile().map_err(|e| e.to_string())?;
        let caps = core.hardware_capabilities().map_err(|e| e.to_string())?;
        let mut slot = core_slot()
            .lock()
            .map_err(|_| "CinemaCore mutex poisoned".to_string())?;
        *slot = Some(core);
        Ok(serde_json::json!({
            "hardware": profile,
            "capabilities": caps,
        }))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_probe_hardware() -> *mut c_char {
    guarded(|| {
        with_core(|core| {
            let hardware = core.hardware_profile().map_err(|e| e.to_string())?;
            let capabilities = core.hardware_capabilities().map_err(|e| e.to_string())?;
            Ok(serde_json::json!({
                "hardware": hardware,
                "capabilities": capabilities,
            }))
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_update_hardware(profile_json: *const c_char) -> *mut c_char {
    guarded(|| {
        let raw = unsafe { read_c_str(profile_json)? };
        let profile: HardwareProfile =
            serde_json::from_str(&raw).map_err(|e| format!("invalid hardware JSON: {e}"))?;
        with_core(|core| {
            core.update_hardware_profile(profile)
                .map_err(|e| e.to_string())
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_scan_dir(
    source_id: *const c_char,
    dir_path: *const c_char,
    is_smb: u8,
) -> *mut c_char {
    guarded(|| {
        let sid = unsafe { read_c_str(source_id)? };
        let path = unsafe { read_c_str(dir_path)? };
        with_core(|core| {
            runtime()
                .block_on(core.scan_local_or_smb(&sid, path, is_smb != 0))
                .map_err(|e| e.to_string())
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_list_library(kind_or_empty: *const c_char, limit: u32) -> *mut c_char {
    guarded(|| {
        let kind_str = unsafe { read_c_str(kind_or_empty)? };
        let kind = if kind_str.trim().is_empty() || kind_str == "all" {
            None
        } else {
            let quoted = format!("\"{}\"", kind_str.trim());
            Some(serde_json::from_str::<MediaKind>(&quoted).map_err(|e| e.to_string())?)
        };
        with_core(|core| {
            core.list_library(kind, limit.clamp(1, 500) as usize)
                .map_err(|e| e.to_string())
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_record_progress(progress_json: *const c_char) -> *mut c_char {
    guarded(|| {
        let raw = unsafe { read_c_str(progress_json)? };
        let progress: WatchProgress =
            serde_json::from_str(&raw).map_err(|e| format!("invalid progress JSON: {e}"))?;
        with_core(|core| {
            core.record_watch_progress(progress)
                .map_err(|e| e.to_string())?;
            Ok(true)
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_get_progress(media_id: *const c_char) -> *mut c_char {
    guarded(|| {
        let id = unsafe { read_c_str(media_id)? };
        with_core(|core| core.get_watch_progress(&id).map_err(|e| e.to_string()))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_resolve_mpv_plan(
    enhancement_json: *const c_char,
    specs_json: *const c_char,
) -> *mut c_char {
    guarded(|| {
        let enh_raw = unsafe { read_c_str(enhancement_json)? };
        let specs_raw = unsafe { read_c_str(specs_json)? };
        let enhancement: EnhancementConfig = serde_json::from_str(&enh_raw)
            .map_err(|e| format!("invalid enhancement JSON: {e}"))?;
        let specs: MediaSpecs =
            serde_json::from_str(&specs_raw).map_err(|e| format!("invalid specs JSON: {e}"))?;
        with_core(|core| {
            core.resolve_mpv_plan(&enhancement, &specs)
                .map_err(|e| e.to_string())
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_evaluate_hint(
    kind_str: *const c_char,
    specs_json: *const c_char,
    enhancement_json: *const c_char,
) -> *mut c_char {
    guarded(|| {
        let k_raw = unsafe { read_c_str(kind_str)? };
        let kind: MediaKind = serde_json::from_str(&format!("\"{}\"", k_raw.trim()))
            .unwrap_or(MediaKind::Unknown);
        let specs_raw = unsafe { read_c_str(specs_json)? };
        let enh_raw = unsafe { read_c_str(enhancement_json)? };
        let specs: MediaSpecs = serde_json::from_str(&specs_raw).map_err(|e| e.to_string())?;
        let enh: EnhancementConfig = serde_json::from_str(&enh_raw).map_err(|e| e.to_string())?;
        with_core(|core| {
            core.evaluate_oneshot_hint(kind, &specs, &enh)
                .map_err(|e| e.to_string())
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_dismiss_hint(hint_key: *const c_char) -> *mut c_char {
    guarded(|| {
        let key = unsafe { read_c_str(hint_key)? };
        with_core(|core| {
            core.dismiss_hint(&key).map_err(|e| e.to_string())?;
            Ok(true)
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_evaluate_watchdog(
    enhancement_json: *const c_char,
    telemetry_json: *const c_char,
) -> *mut c_char {
    guarded(|| {
        let enh_raw = unsafe { read_c_str(enhancement_json)? };
        let tel_raw = unsafe { read_c_str(telemetry_json)? };
        let enh: EnhancementConfig = serde_json::from_str(&enh_raw).map_err(|e| e.to_string())?;
        let tel: PlaybackTelemetry = serde_json::from_str(&tel_raw).map_err(|e| e.to_string())?;
        with_core(|core| {
            core.evaluate_watchdog(&enh, &tel)
                .map_err(|e| e.to_string())
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_cache_usage() -> *mut c_char {
    guarded(|| with_core(|core| core.cache_usage().map_err(|e| e.to_string())))
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_set_cache_quota_mb(quota_mb: u64) -> *mut c_char {
    guarded(|| with_core(|core| core.set_cache_quota_mb(quota_mb).map_err(|e| e.to_string())))
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_clear_cache(category_or_empty: *const c_char) -> *mut c_char {
    guarded(|| {
        let cat = unsafe { read_c_str(category_or_empty)? };
        let opt = if cat.trim().is_empty() {
            None
        } else {
            Some(cat.as_str())
        };
        with_core(|core| core.clear_cache(opt).map_err(|e| e.to_string()))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_parse_stremio_manifest(manifest_json: *const c_char) -> *mut c_char {
    guarded(|| {
        let raw = unsafe { read_c_str(manifest_json)? };
        with_core(|core| {
            core.parse_stremio_manifest_raw(&raw)
                .map_err(|e| e.to_string())
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_parse_stremio_streams(
    addon_id: *const c_char,
    streams_json: *const c_char,
) -> *mut c_char {
    guarded(|| {
        let aid = unsafe { read_c_str(addon_id)? };
        let raw = unsafe { read_c_str(streams_json)? };
        with_core(|core| {
            core.parse_stremio_streams_raw(&aid, &raw)
                .map_err(|e| e.to_string())
        })
    })
}

/// Phase 3 live remote source scanner: JSON `{ "kind": "webdav"|"alist"|"jellyfin"|"emby", ... }`.
#[unsafe(no_mangle)]
pub extern "C" fn cinema_scan_remote_source(req_json: *const c_char) -> *mut c_char {
    guarded(|| {
        let raw = unsafe { read_c_str(req_json)? };
        let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let kind = v["kind"].as_str().unwrap_or_default();
        let source_id = v["source_id"].as_str().unwrap_or(kind);
        let base_url = v["base_url"]
            .as_str()
            .ok_or_else(|| "missing base_url".to_string())?;

        with_core(|core| match kind {
            "webdav" => runtime()
                .block_on(core.scan_webdav(
                    source_id,
                    base_url,
                    v["username"].as_str().map(str::to_string),
                    v["password"].as_str().map(str::to_string),
                ))
                .map_err(|e| e.to_string()),
            "alist" => runtime()
                .block_on(core.scan_alist(
                    source_id,
                    base_url,
                    v["root_path"].as_str().unwrap_or("/"),
                    v["token"].as_str().map(str::to_string),
                ))
                .map_err(|e| e.to_string()),
            "jellyfin" | "emby" => runtime()
                .block_on(core.scan_jellyfin_or_emby(
                    source_id,
                    kind == "emby",
                    base_url,
                    v["user_id"].as_str().unwrap_or_default(),
                    v["api_token"].as_str().unwrap_or_default(),
                ))
                .map_err(|e| e.to_string()),
            other => Err(format!("unsupported remote source kind: {other}")),
        })
    })
}

/// Live Bangumi weekly anime broadcast calendar (no API key required).
#[unsafe(no_mangle)]
pub extern "C" fn cinema_fetch_bangumi_calendar() -> *mut c_char {
    guarded(|| {
        with_core(|core| {
            runtime()
                .block_on(core.fetch_bangumi_calendar())
                .map_err(|e| e.to_string())
        })
    })
}

/// Live TMDB trending + optional Fanart ClearLogo enrichment.
#[unsafe(no_mangle)]
pub extern "C" fn cinema_fetch_tmdb_trending(req_json: *const c_char) -> *mut c_char {
    guarded(|| {
        let raw = unsafe { read_c_str(req_json)? };
        let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let api_key = v["api_key"]
            .as_str()
            .ok_or_else(|| "missing api_key".to_string())?;
        let media_type = v["media_type"].as_str().unwrap_or("all");
        let window = v["window"].as_str().unwrap_or("day");
        let fanart_key = v["fanart_key"].as_str();
        with_core(|core| {
            runtime()
                .block_on(core.fetch_tmdb_trending(api_key, media_type, window, fanart_key))
                .map_err(|e| e.to_string())
        })
    })
}

/// Live HTTP fetch & validation of a Stremio / xCinema addon manifest URL.
#[unsafe(no_mangle)]
pub extern "C" fn cinema_fetch_stremio_manifest_url(url_c: *const c_char) -> *mut c_char {
    guarded(|| {
        let url = unsafe { read_c_str(url_c)? };
        with_core(|core| {
            runtime()
                .block_on(core.fetch_stremio_manifest_url(&url))
                .map_err(|e| e.to_string())
        })
    })
}

/// Runs conflict-free WebDAV oplog sync (with optional NAS Companion service fallback).
#[unsafe(no_mangle)]
pub extern "C" fn cinema_run_sync(req_json: *const c_char) -> *mut c_char {
    guarded(|| {
        let raw = unsafe { read_c_str(req_json)? };
        let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let webdav_url = v["webdav_url"]
            .as_str()
            .ok_or_else(|| "missing webdav_url".to_string())?;
        let peers: Vec<String> = v["peer_devices"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        with_core(|core| {
            runtime()
                .block_on(core.run_webdav_oplog_sync(
                    webdav_url,
                    v["username"].as_str().map(str::to_string),
                    v["password"].as_str().map(str::to_string),
                    peers,
                    v["companion_url"].as_str().map(str::to_string),
                    v["companion_token"].as_str().map(str::to_string),
                ))
                .map_err(|e| e.to_string())
        })
    })
}

/// Discovers LAN DLNA/UPnP MediaRenderers via SSDP M-SEARCH.
#[unsafe(no_mangle)]
pub extern "C" fn cinema_discover_dlna(timeout_ms: u64) -> *mut c_char {
    guarded(|| {
        with_core(|core| {
            runtime()
                .block_on(core.discover_dlna(timeout_ms))
                .map_err(|e| e.to_string())
        })
    })
}

/// Starts LAN Handoff HTTP receiver so phones can push playback straight to this machine.
#[unsafe(no_mangle)]
pub extern "C" fn cinema_start_handoff_receiver(display_name: *const c_char) -> *mut c_char {
    guarded(|| {
        let name = unsafe { read_c_str(display_name)? };
        let bind = std::net::SocketAddr::from(([0, 0, 0, 0], 0));
        with_core(|core| {
            let port = runtime()
                .block_on(core.start_lan_handoff_receiver(bind, &name))
                .map_err(|e| e.to_string())?;
            Ok(serde_json::json!({ "port": port }))
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_poll_handoff() -> *mut c_char {
    guarded(|| with_core(|core| core.poll_incoming_handoff().map_err(|e| e.to_string())))
}

/// Switches between Stage 1 (media_kit) and Stage 2 (custom libmpv 0.42+ & libplacebo)
/// and configures the optional Windows VapourSynth + vs-mlrt (RIFE) enhancer pack path.
#[unsafe(no_mangle)]
pub extern "C" fn cinema_configure_stage(req_json: *const c_char) -> *mut c_char {
    guarded(|| {
        let raw = unsafe { read_c_str(req_json)? };
        let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let stage = match v["stage"].as_str().unwrap_or("stage1_media_kit") {
            "stage2_custom_libplacebo" => {
                core_player::mpv_profile::MpvBackendStage::Stage2CustomLibplacebo
            }
            _ => core_player::mpv_profile::MpvBackendStage::Stage1MediaKit,
        };
        let pack_dir = v["windows_enhancer_pack_dir"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(std::path::PathBuf::from);
        with_core(|core| {
            core.configure_player_stage(stage, pack_dir)
                .map_err(|e| e.to_string())?;
            Ok(true)
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_set_setting(key: *const c_char, val_json: *const c_char) -> *mut c_char {
    guarded(|| {
        let k = unsafe { read_c_str(key)? };
        let v_raw = unsafe { read_c_str(val_json)? };
        let val: serde_json::Value = serde_json::from_str(&v_raw).map_err(|e| e.to_string())?;
        with_core(|core| {
            core.set_setting(&k, &val).map_err(|e| e.to_string())?;
            Ok(true)
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_get_setting(key: *const c_char) -> *mut c_char {
    guarded(|| {
        let k = unsafe { read_c_str(key)? };
        with_core(|core| core.get_setting(&k).map_err(|e| e.to_string()))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_get_purify_profile(media_id: *const c_char) -> *mut c_char {
    guarded(|| {
        let id = unsafe { read_c_str(media_id)? };
        with_core(|core| core.get_purify_profile(&id).map_err(|e| e.to_string()))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cinema_save_purify_profile(
    media_id: *const c_char,
    cfg_json: *const c_char,
) -> *mut c_char {
    guarded(|| {
        let id = unsafe { read_c_str(media_id)? };
        let raw = unsafe { read_c_str(cfg_json)? };
        let cfg: VideoPurifyConfig =
            serde_json::from_str(&raw).map_err(|e| format!("invalid purify config JSON: {e}"))?;
        with_core(|core| {
            core.save_purify_profile(&id, &cfg)
                .map_err(|e| e.to_string())?;
            Ok(true)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn consume_c_json(ptr: *mut c_char) -> serde_json::Value {
        assert!(!ptr.is_null());
        let s = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_string();
        cinema_free_string(ptr);
        serde_json::from_str(&s).unwrap()
    }

    #[test]
    fn c_abi_ffi_roundtrip_initializes_probes_and_resolves_plan() {
        let tmp = tempfile::tempdir().unwrap();
        let dir_c = CString::new(tmp.path().to_string_lossy().as_ref()).unwrap();
        let dev_c = CString::new("ffi-test-win").unwrap();

        let init = consume_c_json(cinema_init(dir_c.as_ptr(), dev_c.as_ptr()));
        assert_eq!(init["ok"], true);
        assert!(init["data"]["hardware"]["gpu_name"].is_string());

        let probe = consume_c_json(cinema_probe_hardware());
        assert_eq!(probe["ok"], true);

        let enh_c = CString::new(serde_json::to_string(&EnhancementConfig::default()).unwrap()).unwrap();
        let specs_c = CString::new(serde_json::to_string(&MediaSpecs::default()).unwrap()).unwrap();
        let plan = consume_c_json(cinema_resolve_mpv_plan(enh_c.as_ptr(), specs_c.as_ptr()));
        assert_eq!(plan["ok"], true);
        assert!(plan["data"]["properties"]["hwdec"].is_string());

        let cache = consume_c_json(cinema_cache_usage());
        assert_eq!(cache["ok"], true);
        assert_eq!(cache["data"]["quota_bytes"], 500 * 1024 * 1024);
    }
}
