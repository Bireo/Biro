//! Standalone Personal Cinema Rust Web Server CLI entry point.

use std::path::PathBuf;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter("cinema_server=info,warn")
        .init();

    let port: u16 = std::env::var("CINEMA_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8787);

    let data_dir = std::env::var("CINEMA_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir().join("personal-cinema-web-data"));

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
