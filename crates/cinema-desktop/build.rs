fn main() {
    #[cfg(target_os = "windows")]
    {
        // Export NVIDIA Optimus & AMD PowerXpress dGPU hints into the PE Export Directory
        // so GetProcAddress(GetModuleHandle(NULL), ...) finds them even with LTO + strip.
        let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
        if target_env == "msvc" {
            println!("cargo:rustc-link-arg-bin=Biro=/EXPORT:NvOptimusEnablement,DATA");
            println!("cargo:rustc-link-arg-bin=Biro=/EXPORT:AmdPowerXpressRequestHighPerformance,DATA");
        } else if let Some(out_dir) = std::env::var_os("OUT_DIR") {
            let def_path = std::path::PathBuf::from(out_dir).join("gpu_exports.def");
            let def = "EXPORTS\n    NvOptimusEnablement DATA\n    AmdPowerXpressRequestHighPerformance DATA\n";
            if std::fs::write(&def_path, def).is_ok() {
                println!("cargo:rustc-link-arg-bin=Biro={}", def_path.display());
            }
        }

        let ico = std::path::Path::new("../../assets/icons/biro.ico");
        println!("cargo:rerun-if-changed={}", ico.display());
        if ico.exists() {
            // Stage icon into ASCII OUT_DIR so GNU windres doesn't fail on non-ASCII repo paths.
            let icon_path = std::env::var_os("OUT_DIR")
                .map(|dir| std::path::PathBuf::from(dir).join("biro.ico"))
                .filter(|dst| std::fs::copy(ico, dst).is_ok())
                .unwrap_or_else(|| ico.to_path_buf());
            let mut res = tauri_winres::WindowsResource::new();
            res.set_icon(&icon_path.to_string_lossy());
            res.set("ProductName", "Biro");
            res.set("FileDescription", "Biro · 旗舰高清私人影院");
            res.set("CompanyName", "Biro");
            res.set("LegalCopyright", "Biro");
            if let Err(err) = res.compile() {
                println!("cargo:warning=tauri-winres compile skipped: {err}");
            }
        }
    }
}
