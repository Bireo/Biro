//! Standalone Personal Cinema Rust Web Server CLI entry point.

use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Default, Deserialize)]
struct BootstrapStorageLocation {
    #[serde(default)]
    data_root: String,
    #[serde(default)]
    #[allow(dead_code)]
    torrent_dir: String,
}

fn bootstrap_storage_config_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let trimmed = local_app.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed)
                    .join("Biro")
                    .join("storage_location.json");
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed)
                    .join(".config")
                    .join("Biro")
                    .join("storage_location.json");
            }
        }
    }
    std::env::temp_dir()
        .join("Biro")
        .join("storage_location.json")
}

fn default_data_root() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let trimmed = local_app.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed).join("Biro").join("data");
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed)
                    .join(".local")
                    .join("share")
                    .join("Biro")
                    .join("data");
            }
        }
    }
    std::env::temp_dir().join("Biro").join("data")
}

fn resolve_data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("CINEMA_DATA_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }

    if let Ok(raw) = std::fs::read_to_string(bootstrap_storage_config_path()) {
        if let Ok(cfg) = serde_json::from_str::<BootstrapStorageLocation>(&raw) {
            let trimmed = cfg.data_root.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }

    let default_root = default_data_root();
    let legacy = std::env::temp_dir().join("personal-cinema-web-data");
    if legacy.join("cinema.db").is_file() && !default_root.join("cinema.db").is_file() {
        return legacy;
    }

    default_root
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter("cinema_server=info,warn")
        .init();

    let port: u16 = std::env::var("CINEMA_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8787);

    let data_dir = resolve_data_dir();

    let web_root = std::env::var("CINEMA_WEB_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("apps/cinema_web"));

    let (addr, handle) = cinema_server::start_embedded_server(
        data_dir,
        web_root,
        port,
        "web-windows-host",
    )
    .await
    .expect("failed to start Personal Cinema server");

    println!("CINEMA_WEB_READY http://{addr}");
    let _ = handle.await;
}
