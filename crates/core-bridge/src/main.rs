//! CLI diagnostic & verification runner for Cinema Core Phase 1.
//! Usage:
//!   cinema-cli probe               - Print live hardware profile & adaptive capability tier
//!   cinema-cli scan <dir>          - Scan & smart-parse a local/SMB video directory

use core_bridge::CinemaCore;
use std::env;
use std::path::PathBuf;

#[tokio::main]
async fn main() {
    let args: Vec<String> = env::args().collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("probe");

    let data_dir = env::temp_dir().join("personal-cinema-cli");
    let core = match CinemaCore::init(&data_dir, "cli-host") {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Failed to initialize CinemaCore: {e}");
            std::process::exit(1);
        }
    };

    match cmd {
        "probe" => {
            let profile = core.hardware_profile().expect("probe profile");
            let caps = core.hardware_capabilities().expect("compute caps");
            let out = serde_json::json!({
                "hardware_profile": profile,
                "adaptive_capabilities": caps,
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
        }
        "scan" => {
            let Some(dir) = args.get(2) else {
                eprintln!("Usage: cinema-cli scan <directory_path>");
                std::process::exit(2);
            };
            match core.scan_local_or_smb("cli:scan", PathBuf::from(dir), false).await {
                Ok(items) => {
                    println!("{}", serde_json::to_string_pretty(&items).unwrap());
                }
                Err(e) => {
                    eprintln!("Scan failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        _ => {
            eprintln!("Unknown command '{cmd}'. Available: probe | scan <dir>");
            std::process::exit(2);
        }
    }
}
