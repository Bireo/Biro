//! Mobile FFI bridge embedding the full Biro Rust `cinema-server` inside native Android (JNI)
//! and iOS/iPadOS (Swift C FFI) applications on loopback `127.0.0.1:<port>`.

use std::ffi::{c_char, CStr, CString};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

struct RunningServer {
    port: u16,
    migration_nonce: Option<String>,
    handle: tokio::task::JoinHandle<()>,
    _runtime: tokio::runtime::Runtime,
}

fn server_slot() -> &'static Mutex<Option<RunningServer>> {
    static SLOT: OnceLock<Mutex<Option<RunningServer>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn last_error_slot() -> &'static Mutex<CString> {
    static ERR_SLOT: OnceLock<Mutex<CString>> = OnceLock::new();
    ERR_SLOT.get_or_init(|| Mutex::new(CString::new("").unwrap()))
}

fn set_last_error(msg: &str) {
    let clean = msg.replace('\0', " ");
    if let Ok(mut guard) = last_error_slot().lock() {
        if let Ok(cs) = CString::new(clean) {
            *guard = cs;
        }
    }
}

fn init_tracing_once() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        let _ = tracing_subscriber::fmt()
            .with_env_filter("cinema_server=info,warn")
            .try_init();
    });
}

fn may_use_ephemeral_fallback(preferred_port: u16, strict_preferred_port: bool) -> bool {
    preferred_port != 0 && !strict_preferred_port
}
fn port_matches_policy(preferred_port: u16, actual_port: u16, strict_preferred_port: bool) -> bool {
    !strict_preferred_port || (preferred_port != 0 && actual_port == preferred_port)
}

fn start_server_inner(
    data_dir: &str,
    web_root: &str,
    preferred_port: u16,
    device_name: &str,
    strict_preferred_port: bool,
    migration_nonce: Option<String>,
) -> Result<u16, String> {
    init_tracing_once();
    if strict_preferred_port && preferred_port == 0 { return Err("fixed migration port required".into()); }
    if migration_nonce.is_some() && !strict_preferred_port { return Err("migration needs strict port".into()); }

    let mut guard = server_slot()
        .lock()
        .map_err(|_| "server mutex poisoned".to_string())?;
    if let Some(existing) = guard.as_ref() {
        if !existing.handle.is_finished() {
            if !port_matches_policy(preferred_port, existing.port, strict_preferred_port) ||
                existing.migration_nonce.as_deref() != migration_nonce.as_deref() {
                return Err("existing server session does not match requested migration origin".into());
            }
            return Ok(existing.port);
        }
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .map_err(|e| format!("failed to build tokio runtime: {e}"))?;

    let data_path = PathBuf::from(data_dir);
    let web_path = PathBuf::from(web_root);
    let dev_name = if device_name.trim().is_empty() {
        "Biro-Mobile".to_string()
    } else {
        device_name.to_string()
    };

    let nonce_for_server=migration_nonce.clone();
    let (addr, handle) = runtime.block_on(async move {
        let started=if let Some(nonce)=nonce_for_server {
            cinema_server::start_embedded_server_with_migration_nonce(
                data_path.clone(),web_path.clone(),preferred_port,&dev_name,nonce
            ).await
        } else {
            cinema_server::start_embedded_server(data_path.clone(),web_path.clone(),preferred_port,&dev_name).await
        };
        match started {
            Ok(v) => Ok(v),
            Err(_) if may_use_ephemeral_fallback(preferred_port, strict_preferred_port) => {
                cinema_server::start_embedded_server(data_path, web_path, 0, &dev_name).await
            }
            Err(e) => Err(e),
        }
    })?;

    let bound_port = addr.port();
    if !port_matches_policy(preferred_port, bound_port, strict_preferred_port) {
        handle.abort(); return Err("fixed migration port not bound".into());
    }
    *guard = Some(RunningServer {
        port: bound_port,
        migration_nonce,
        handle,
        _runtime: runtime,
    });
    Ok(bound_port)
}

fn stop_server_inner() {
    if let Ok(mut guard) = server_slot().lock() {
        if let Some(srv) = guard.take() {
            srv.handle.abort();
        }
    }
}

/// C FFI entry point for iOS/iPadOS Swift apps.
/// Returns the bound localhost TCP port (> 0) on success, or 0 on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn biro_mobile_start_server(
    data_dir: *const c_char,
    web_root: *const c_char,
    preferred_port: u16,
    device_name: *const c_char,
) -> u16 {
    if data_dir.is_null() || web_root.is_null() {
        set_last_error("invalid null path pointer");
        return 0;
    }
    let data_str = match unsafe { CStr::from_ptr(data_dir) }.to_str() {
        Ok(s) => s,
        Err(_) => {
            set_last_error("invalid utf-8 data_dir");
            return 0;
        }
    };
    let web_str = match unsafe { CStr::from_ptr(web_root) }.to_str() {
        Ok(s) => s,
        Err(_) => {
            set_last_error("invalid utf-8 web_root");
            return 0;
        }
    };
    let dev_str = if device_name.is_null() {
        "Biro-iOS"
    } else {
        unsafe { CStr::from_ptr(device_name) }
            .to_str()
            .unwrap_or("Biro-iOS")
    };

    match start_server_inner(data_str, web_str, preferred_port, dev_str, false, None) {
        Ok(port) => {
            set_last_error("");
            port
        }
        Err(err) => {
            tracing::error!("biro_mobile_start_server failed: {err}");
            set_last_error(&err);
            0
        }
    }
}

/// Returns the last startup error as a null-terminated UTF-8 C string (empty if none).
#[unsafe(no_mangle)]
pub extern "C" fn biro_mobile_last_error() -> *const c_char {
    match last_error_slot().lock() {
        Ok(guard) => guard.as_ptr(),
        Err(_) => c"error lock poisoned".as_ptr(),
    }
}

/// C FFI shutdown hook for iOS/iPadOS.
#[unsafe(no_mangle)]
pub extern "C" fn biro_mobile_stop_server() {
    stop_server_inner();
}

#[cfg(target_os = "android")]
mod android_jni {
    use super::{start_server_inner, stop_server_inner};
    use jni::objects::{JClass, JString};
    use jni::sys::jint;
    use jni::JNIEnv;

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_io_biro_cinema_BiroNative_nativeStartServer(
        mut env: JNIEnv,
        _class: JClass,
        data_dir: JString,
        web_root: JString,
        preferred_port: jint,
        device_name: JString,
    ) -> jint {
        let data_str: String = match env.get_string(&data_dir) {
            Ok(s) => s.into(),
            Err(_) => return 0,
        };
        let web_str: String = match env.get_string(&web_root) {
            Ok(s) => s.into(),
            Err(_) => return 0,
        };
        let dev_str: String = env
            .get_string(&device_name)
            .map(Into::into)
            .unwrap_or_else(|_| "Biro-Android".to_string());
        let port_u16 = u16::try_from(preferred_port.max(0)).unwrap_or(0);

        // Existing JNI ABI for the legacy package remains unchanged; only
        // the distinct migration method below can configure the migration API.
        match start_server_inner(&data_str, &web_str, port_u16, &dev_str, false, None) {
            Ok(port) => port as jint,
            Err(err) => {
                tracing::error!("nativeStartServer failed: {err}");
                0
            }
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_io_biro_cinema_BiroNative_nativeStartServerWithMigrationNonce(
        mut env: JNIEnv,
        _class: JClass,
        data_dir: JString,
        web_root: JString,
        preferred_port: jint,
        device_name: JString,
        migration_nonce: JString,
    ) -> jint {
        const ANDROID_MIGRATION_PORT: jint=18790;
        if preferred_port!=ANDROID_MIGRATION_PORT{return 0;}
        let data_str:String=match env.get_string(&data_dir){Ok(s)=>s.into(),Err(_)=>return 0};
        let web_str:String=match env.get_string(&web_root){Ok(s)=>s.into(),Err(_)=>return 0};
        let dev_str:String=match env.get_string(&device_name){Ok(s)=>s.into(),Err(_)=>return 0};
        let nonce:String=match env.get_string(&migration_nonce){Ok(s)=>s.into(),Err(_)=>return 0};
        if nonce.len()!=43||!nonce.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_'){return 0;}
        match start_server_inner(&data_str,&web_str,ANDROID_MIGRATION_PORT as u16,&dev_str,true,Some(nonce)){
            Ok(port)=>port as jint,
            Err(_)=>{tracing::error!("migration backend failed to start");0}
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_io_biro_cinema_BiroNative_nativeStopServer(
        _env: JNIEnv,
        _class: JClass,
    ) {
        stop_server_inner();
    }
}
