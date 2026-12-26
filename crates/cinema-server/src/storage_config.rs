//! Cross-platform storage path configuration, validation, safe migration, and OS folder helpers
//! for Biro's data root, LRU cache, enhancer/shader packs, and torrent cache directories.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Persistent bootstrap configuration stored at a fixed per-user location so Biro knows
/// where the user's data root and custom sub-directories live before opening SQLite.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct StoragePathsConfig {
    /// Custom data root directory (empty = platform default data root).
    #[serde(default)]
    pub data_root: String,
    /// Custom LRU artwork/subtitle cache directory (empty = `<effective_data_root>/cache`).
    #[serde(default)]
    pub cache_dir: String,
    /// Custom packs root directory (empty = `<effective_data_root>`, containing `enhancer-pack` and `shaders`).
    #[serde(default)]
    pub packs_dir: String,
    /// Custom rqbit torrent cache directory (empty = `<effective_data_root>/torrents`).
    #[serde(default)]
    pub torrent_dir: String,
}

/// Resolved runtime and next-startup storage directories exposed to the server and UI.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct EffectiveStoragePaths {
    pub config_file: PathBuf,
    pub default_data_root: PathBuf,
    pub active_data_root: PathBuf,
    pub configured_data_root: PathBuf,
    pub cache_dir: PathBuf,
    pub packs_dir: PathBuf,
    pub torrent_dir: PathBuf,
    pub restart_required_for_db: bool,
}

/// Summary returned by [`migrate_dir_safe`].
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationSummary {
    pub copied_files: usize,
    pub copied_bytes: u64,
    pub skipped_same: bool,
    pub warnings: Vec<String>,
}

/// Fixed bootstrap pointer file path:
/// - Windows: `%LOCALAPPDATA%\Biro\storage_location.json` (fallback: `<temp>/Biro/storage_location.json`)
/// - iOS: `$HOME/Library/Application Support/Biro/storage_location.json` (sandbox-writable)
/// - Unix/macOS: `$HOME/.config/Biro/storage_location.json` (fallback: `<temp>/Biro/storage_location.json`)
pub fn bootstrap_config_path() -> PathBuf {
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
    #[cfg(target_os = "ios")]
    {
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed)
                    .join("Library")
                    .join("Application Support")
                    .join("Biro")
                    .join("storage_location.json");
            }
        }
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "ios")))]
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

/// Default Biro data root directory:
/// - Windows: `%LOCALAPPDATA%\Biro\data` (fallback: `<temp>/Biro/data`)
/// - iOS: `$HOME/Library/Application Support/Biro` (sandbox-writable; `$HOME/` root is read-only on iOS!)
/// - Unix/macOS: `$HOME/.local/share/Biro/data` (fallback: `<temp>/Biro/data`)
pub fn default_data_root() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let trimmed = local_app.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed).join("Biro").join("data");
            }
        }
    }
    #[cfg(target_os = "ios")]
    {
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed)
                    .join("Library")
                    .join("Application Support")
                    .join("Biro");
            }
        }
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "ios")))]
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

/// Loads `StoragePathsConfig` from [`bootstrap_config_path`], returning `Default` if missing or invalid.
pub fn load_storage_config() -> StoragePathsConfig {
    load_storage_config_from(&bootstrap_config_path())
}

fn load_storage_config_from(path: &Path) -> StoragePathsConfig {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return StoragePathsConfig::default();
    };
    serde_json::from_str::<StoragePathsConfig>(&raw).unwrap_or_default()
}

/// Saves `StoragePathsConfig` atomically as pretty JSON to [`bootstrap_config_path`].
pub fn save_storage_config(cfg: &StoragePathsConfig) -> Result<(), String> {
    save_storage_config_to(&bootstrap_config_path(), cfg)
}

fn save_storage_config_to(path: &Path, cfg: &StoragePathsConfig) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("无效的配置文件路径: {}", path.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("无法创建配置目录 {}: {e}", parent.display()))?;

    let payload = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("序列化存储配置失败: {e}"))?;

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("storage_location.json");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{nanos}", std::process::id()));

    {
        let mut file = std::fs::File::create(&tmp_path)
            .map_err(|e| format!("无法创建临时配置文件 {}: {e}", tmp_path.display()))?;
        if let Err(e) = file.write_all(payload.as_bytes()) {
            drop(file);
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("写入临时配置文件失败: {e}"));
        }
        let _ = file.sync_all();
    }

    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("保存存储配置文件失败 {}: {e}", path.display()));
    }
    Ok(())
}

/// Resolves the startup data directory with strict priority:
/// 1. `env_override` (if non-empty)
/// 2. `load_storage_config().data_root` (if non-empty)
/// 3. `legacy_fallback` ONLY if `<legacy_fallback>/cinema.db` exists AND `<default_data_root>/cinema.db` does NOT exist
/// 4. [`default_data_root()`]
pub fn resolve_startup_data_dir(
    env_override: Option<PathBuf>,
    legacy_fallback: Option<PathBuf>,
) -> PathBuf {
    let cfg = load_storage_config();
    resolve_startup_data_dir_with(
        env_override,
        &cfg.data_root,
        legacy_fallback,
        default_data_root(),
    )
}

fn resolve_startup_data_dir_with(
    env_override: Option<PathBuf>,
    configured_data_root: &str,
    legacy_fallback: Option<PathBuf>,
    default_root: PathBuf,
) -> PathBuf {
    if let Some(env_dir) = env_override {
        if is_non_empty_path(&env_dir) {
            return trim_path_if_utf8(env_dir);
        }
    }
    let cfg_trimmed = configured_data_root.trim();
    if !cfg_trimmed.is_empty() {
        return PathBuf::from(cfg_trimmed);
    }
    if let Some(legacy) = legacy_fallback {
        if is_non_empty_path(&legacy)
            && legacy.join("cinema.db").is_file()
            && !default_root.join("cinema.db").is_file()
        {
            return legacy;
        }
    }
    default_root
}

/// Computes the effective storage paths given the currently active server data root and the
/// configured [`StoragePathsConfig`].
pub fn resolve_effective_paths(
    active_data_root: &Path,
    cfg: &StoragePathsConfig,
) -> EffectiveStoragePaths {
    let config_file = bootstrap_config_path();
    let default_root = default_data_root();

    let configured_data_root = {
        let trimmed = cfg.data_root.trim();
        if !trimmed.is_empty() {
            PathBuf::from(trimmed)
        } else if let Some(env_dir) = std::env::var_os("CINEMA_DATA_DIR")
            .map(PathBuf::from)
            .filter(|p| is_non_empty_path(p))
        {
            trim_path_if_utf8(env_dir)
        } else if is_non_empty_path(active_data_root) {
            // Always honor the caller/sandbox-provided active_data_root when no custom data_root is set.
            // Critical on iOS/Android where the host passes the app sandbox directory (e.g. Library/Application Support/Biro)
            // and $HOME root is read-only (EPERM).
            active_data_root.to_path_buf()
        } else {
            default_root.clone()
        }
    };

    let restart_required_for_db = !paths_equivalent(active_data_root, &configured_data_root);

    let cache_dir = {
        let trimmed = cfg.cache_dir.trim();
        if !trimmed.is_empty() {
            PathBuf::from(trimmed)
        } else {
            configured_data_root.join("cache")
        }
    };

    let packs_dir = {
        let trimmed = cfg.packs_dir.trim();
        if !trimmed.is_empty() {
            PathBuf::from(trimmed)
        } else {
            configured_data_root.clone()
        }
    };

    let torrent_dir = {
        let trimmed = cfg.torrent_dir.trim();
        if !trimmed.is_empty() {
            PathBuf::from(trimmed)
        } else {
            configured_data_root.join("torrents")
        }
    };

    EffectiveStoragePaths {
        config_file,
        default_data_root: default_root,
        active_data_root: active_data_root.to_path_buf(),
        configured_data_root,
        cache_dir,
        packs_dir,
        torrent_dir,
        restart_required_for_db,
    }
}

/// Validates that `path` is a clean absolute directory path, creates it if needed, and performs
/// a real `.biro_write_probe` write + delete test to verify write permissions.
pub fn validate_writable_dir(path: &Path) -> Result<PathBuf, String> {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("目录路径不能为空".into());
    }
    if trimmed.contains('\0') || trimmed.contains('\r') || trimmed.contains('\n') {
        return Err("目录路径包含非法控制字符".into());
    }

    let candidate = PathBuf::from(trimmed);
    if !candidate.is_absolute() {
        return Err(format!("请输入绝对路径，不能使用相对路径: {trimmed}"));
    }
    if candidate.exists() && !candidate.is_dir() {
        return Err(format!("目标路径已存在且不是目录: {}", candidate.display()));
    }

    std::fs::create_dir_all(&candidate)
        .map_err(|e| format!("无法创建目录 {}: {e}", candidate.display()))?;

    let probe = candidate.join(".biro_write_probe");
    if let Err(e) = std::fs::write(&probe, b"biro-write-check") {
        return Err(format!("目录不可写 {}: {e}", candidate.display()));
    }
    if let Err(e) = std::fs::remove_file(&probe) {
        return Err(format!("目录写入测试文件无法清理 {}: {e}", probe.display()));
    }

    let resolved = std::fs::canonicalize(&candidate)
        .map(strip_verbatim_prefix)
        .unwrap_or(candidate);
    Ok(resolved)
}

/// Safely copies all files from `src` into `dst` while preserving relative directory structure.
/// - Returns `skipped_same = true` when `src` does not exist or points to the same path as `dst`.
/// - Rejects migrating a directory into its own descendant (`dst` inside `src`).
/// - Skips SQLite transient WAL/SHM/journal lock files and probe files safely.
/// - Records non-fatal warnings for locked/unreadable files instead of aborting.
/// - Never deletes `src` so user data stays intact.
pub fn migrate_dir_safe(src: &Path, dst: &Path) -> Result<MigrationSummary, String> {
    if !src.exists() {
        return Ok(MigrationSummary {
            skipped_same: true,
            ..MigrationSummary::default()
        });
    }
    if !src.is_dir() {
        return Err(format!("源路径不是目录: {}", src.display()));
    }

    let norm_src = normalize_for_compare(src);
    let norm_dst = normalize_for_compare(dst);

    if norm_src == norm_dst {
        return Ok(MigrationSummary {
            skipped_same: true,
            ..MigrationSummary::default()
        });
    }
    if norm_dst.starts_with(&norm_src) {
        return Err(format!(
            "目标目录 {} 不能位于源目录 {} 内部",
            dst.display(),
            src.display()
        ));
    }

    std::fs::create_dir_all(dst)
        .map_err(|e| format!("无法创建目标目录 {}: {e}", dst.display()))?;

    let mut summary = MigrationSummary::default();
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    if let Ok(canon) = std::fs::canonicalize(src) {
        visited_dirs.insert(canon);
    }

    let mut stack: Vec<(PathBuf, PathBuf)> = vec![(src.to_path_buf(), dst.to_path_buf())];
    while let Some((cur_src, cur_dst)) = stack.pop() {
        let entries = match std::fs::read_dir(&cur_src) {
            Ok(rd) => rd,
            Err(e) => {
                summary
                    .warnings
                    .push(format!("无法读取目录 {}: {e}", cur_src.display()));
                continue;
            }
        };

        for entry_res in entries {
            let entry = match entry_res {
                Ok(e) => e,
                Err(e) => {
                    summary
                        .warnings
                        .push(format!("读取目录项失败 ({}): {e}", cur_src.display()));
                    continue;
                }
            };

            let src_path = entry.path();
            let file_type = match entry.file_type() {
                Ok(ft) => ft,
                Err(e) => {
                    summary
                        .warnings
                        .push(format!("无法获取文件类型 {}: {e}", src_path.display()));
                    continue;
                }
            };

            if file_type.is_symlink() {
                summary
                    .warnings
                    .push(format!("已跳过符号链接: {}", src_path.display()));
                continue;
            }

            let file_name = entry.file_name();
            let dst_path = cur_dst.join(&file_name);

            if file_type.is_dir() {
                if let Ok(canon) = std::fs::canonicalize(&src_path) {
                    if !visited_dirs.insert(canon) {
                        continue;
                    }
                }
                if let Err(e) = std::fs::create_dir_all(&dst_path) {
                    summary
                        .warnings
                        .push(format!("无法创建子目录 {}: {e}", dst_path.display()));
                    continue;
                }
                stack.push((src_path, dst_path));
            } else if file_type.is_file() {
                if should_skip_transient_file(&file_name) {
                    continue;
                }
                if let Some(parent) = dst_path.parent() {
                    if let Err(e) = std::fs::create_dir_all(parent) {
                        summary
                            .warnings
                            .push(format!("无法创建父目录 {}: {e}", parent.display()));
                        continue;
                    }
                }
                match std::fs::copy(&src_path, &dst_path) {
                    Ok(bytes) => {
                        summary.copied_files += 1;
                        summary.copied_bytes = summary.copied_bytes.saturating_add(bytes);
                    }
                    Err(e) => {
                        summary.warnings.push(format!(
                            "跳过正在占用或无法复制的文件 {}: {e}",
                            src_path.display()
                        ));
                    }
                }
            }
        }
    }

    Ok(summary)
}

/// Fast recursive byte-size calculator with depth bound and symlink-loop protection.
pub fn measure_dir_bytes(path: &Path, max_depth: usize) -> u64 {
    if !path.exists() {
        return 0;
    }
    if path.is_file() {
        return path.metadata().map(|m| m.len()).unwrap_or(0);
    }

    let mut total: u64 = 0;
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    if let Ok(canon) = std::fs::canonicalize(path) {
        visited_dirs.insert(canon);
    }

    let mut stack: Vec<(PathBuf, usize)> = vec![(path.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_file() {
                if let Ok(md) = entry.metadata() {
                    total = total.saturating_add(md.len());
                }
            } else if ft.is_dir() && depth < max_depth {
                let p = entry.path();
                if let Ok(canon) = std::fs::canonicalize(&p) {
                    if !visited_dirs.insert(canon) {
                        continue;
                    }
                }
                stack.push((p, depth + 1));
            }
        }
    }
    total
}

/// Opens a native folder selection dialog synchronously (intended to be called from `spawn_blocking`).
/// - Windows: launches hidden STA PowerShell with `System.Windows.Forms.FolderBrowserDialog`.
/// - Non-Windows: returns a clear localized error instructing manual absolute path input.
#[cfg(target_os = "windows")]
pub fn pick_folder_blocking(title: &str) -> Result<Option<String>, String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let prompt = if title.trim().is_empty() {
        "选择存储目录"
    } else {
        title.trim()
    };

    let ps_script = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
$owner = New-Object System.Windows.Forms.Form
$owner.TopMost = $true
$owner.ShowInTaskbar = $false
$dialog = New-Object System.Windows.Forms.FolderBrowserDialog
$dialog.Description = $env:BIRO_FOLDER_PICKER_TITLE
$dialog.ShowNewFolderButton = $true
$res = $dialog.ShowDialog($owner)
$owner.Dispose()
if ($res -eq [System.Windows.Forms.DialogResult]::OK) {
    [Console]::Out.Write($dialog.SelectedPath)
}
"#;

    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            ps_script,
        ])
        .env("BIRO_FOLDER_PICKER_TITLE", prompt)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("无法启动系统目录选择器: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("系统目录选择器异常退出: {}", output.status)
        } else {
            format!("系统目录选择器调用失败: {stderr}")
        });
    }

    let picked = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if picked.is_empty() {
        Ok(None)
    } else {
        Ok(Some(picked))
    }
}

/// Opens a native folder selection dialog synchronously (non-Windows fallback).
#[cfg(not(target_os = "windows"))]
pub fn pick_folder_blocking(_title: &str) -> Result<Option<String>, String> {
    Err("当前平台不支持系统目录选择器，请手动输入绝对路径".into())
}

/// Ensures `path` exists and reveals/opens it in the operating system's native file manager.
pub fn open_folder_in_os(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path)
        .map_err(|e| format!("无法创建目标目录 {}: {e}", path.display()))?;

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(path)
            .spawn()
            .map_err(|e| format!("无法打开资源管理器: {e}"))?;
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("无法打开 Finder: {e}"))?;
        return Ok(());
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("无法打开文件管理器: {e}"))?;
        return Ok(());
    }

    #[cfg(not(any(target_os = "windows", unix)))]
    {
        Err("当前平台不支持直接打开系统目录".into())
    }
}

fn is_non_empty_path(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.to_str().map(|s| !s.trim().is_empty()).unwrap_or(true)
}

fn trim_path_if_utf8(path: PathBuf) -> PathBuf {
    match path.to_str() {
        Some(s) => PathBuf::from(s.trim()),
        None => path,
    }
}

fn is_legacy_temp_data_dir(path: &Path) -> bool {
    let legacy = std::env::temp_dir().join("personal-cinema-web-data");
    paths_equivalent(path, &legacy)
}

fn should_skip_transient_file(name: &std::ffi::OsStr) -> bool {
    let lower = name.to_string_lossy().to_ascii_lowercase();
    lower == ".biro_write_probe"
        || lower == "cinema.db-wal"
        || lower == "cinema.db-shm"
        || lower == "cinema.db-journal"
        || lower.ends_with(".db-wal")
        || lower.ends_with(".db-shm")
        || lower.ends_with(".db-journal")
}

fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let s = path.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Resolves the deepest existing ancestor via `canonicalize` (catching junctions/symlinks/8.3 names),
/// strips Windows verbatim `\\?\` prefixes, appends any remaining lexical segments, and lowercases on Windows.
fn normalize_for_compare(path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut suffix_parts: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        if let Some(name) = existing.file_name() {
            suffix_parts.push(name.to_os_string());
        } else {
            break;
        }
        if !existing.pop() {
            break;
        }
    }

    let mut base = if existing.exists() {
        std::fs::canonicalize(&existing)
            .map(strip_verbatim_prefix)
            .unwrap_or(existing)
    } else {
        existing
    };
    for part in suffix_parts.into_iter().rev() {
        base.push(part);
    }
    let normalized = lexical_normalize(&base);

    #[cfg(target_os = "windows")]
    {
        PathBuf::from(normalized.to_string_lossy().to_ascii_lowercase())
    }
    #[cfg(not(target_os = "windows"))]
    {
        normalized
    }
}

fn paths_equivalent(a: &Path, b: &Path) -> bool {
    normalize_for_compare(a) == normalize_for_compare(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "biro_storage_cfg_test_{label}_{}_{n}_{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).expect("create test temp dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn config_load_and_save_roundtrip() {
        let tmp = TempDirGuard::new("roundtrip");
        let cfg_file = tmp.path().join("nested").join("storage_location.json");

        // Missing file returns default
        let missing = load_storage_config_from(&cfg_file);
        assert_eq!(missing, StoragePathsConfig::default());

        // Save and reload
        let sample = StoragePathsConfig {
            data_root: r"D:\BiroData".into(),
            cache_dir: r"D:\BiroCache".into(),
            packs_dir: r"E:\BiroPacks".into(),
            torrent_dir: r"F:\BiroTorrents".into(),
        };
        save_storage_config_to(&cfg_file, &sample).unwrap();
        let loaded = load_storage_config_from(&cfg_file);
        assert_eq!(loaded, sample);

        // Corrupt JSON gracefully falls back to default
        std::fs::write(&cfg_file, b"{not valid json").unwrap();
        assert_eq!(load_storage_config_from(&cfg_file), StoragePathsConfig::default());
    }

    #[test]
    fn startup_data_dir_priority_and_legacy_preservation() {
        let tmp = TempDirGuard::new("priority");
        let env_dir = tmp.path().join("env");
        let cfg_dir = tmp.path().join("cfg");
        let legacy_dir = tmp.path().join("legacy");
        let default_dir = tmp.path().join("default");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        std::fs::create_dir_all(&default_dir).unwrap();
        std::fs::write(legacy_dir.join("cinema.db"), b"legacy-db").unwrap();

        // 1. env_override wins over everything
        assert_eq!(
            resolve_startup_data_dir_with(
                Some(env_dir.clone()),
                &cfg_dir.to_string_lossy(),
                Some(legacy_dir.clone()),
                default_dir.clone(),
            ),
            env_dir
        );

        // 2. configured data_root wins over legacy & default
        assert_eq!(
            resolve_startup_data_dir_with(
                None,
                &cfg_dir.to_string_lossy(),
                Some(legacy_dir.clone()),
                default_dir.clone(),
            ),
            cfg_dir
        );

        // 3. legacy preserved when legacy has cinema.db and default does not
        assert_eq!(
            resolve_startup_data_dir_with(
                None,
                "",
                Some(legacy_dir.clone()),
                default_dir.clone(),
            ),
            legacy_dir
        );

        // 4. default wins once default has cinema.db
        std::fs::write(default_dir.join("cinema.db"), b"new-db").unwrap();
        assert_eq!(
            resolve_startup_data_dir_with(
                None,
                "",
                Some(legacy_dir.clone()),
                default_dir.clone(),
            ),
            default_dir
        );
    }

    #[test]
    fn validate_writable_dir_checks_absolute_and_write_probe() {
        let tmp = TempDirGuard::new("writable");

        // Rejects empty & relative paths
        assert!(validate_writable_dir(Path::new("")).is_err());
        assert!(validate_writable_dir(Path::new("   ")).is_err());
        assert!(validate_writable_dir(Path::new("relative/sub")).is_err());

        // Rejects existing regular file
        let file_path = tmp.path().join("plain_file.txt");
        std::fs::write(&file_path, b"hello").unwrap();
        assert!(validate_writable_dir(&file_path).is_err());

        // Creates nested dir, verifies probe is cleaned up
        let new_dir = tmp.path().join("a").join("b");
        let resolved = validate_writable_dir(&new_dir).unwrap();
        assert!(resolved.is_dir());
        assert!(!resolved.join(".biro_write_probe").exists());
    }

    #[test]
    fn migrate_dir_safe_rejects_nested_and_handles_same_dir() {
        let tmp = TempDirGuard::new("migrate_guards");
        let src = tmp.path().join("src");
        std::fs::create_dir_all(&src).unwrap();

        // Same directory => skipped_same
        let same = migrate_dir_safe(&src, &src).unwrap();
        assert!(same.skipped_same);
        assert_eq!(same.copied_files, 0);

        // Non-existent source => skipped_same
        let missing = migrate_dir_safe(&tmp.path().join("does_not_exist"), &src).unwrap();
        assert!(missing.skipped_same);

        // Copying into descendant must be rejected
        let nested_dst = src.join("sub").join("child");
        assert!(migrate_dir_safe(&src, &nested_dst).is_err());

        // Sibling with matching prefix string (`src2` vs `src`) must NOT be rejected
        let sibling_dst = tmp.path().join("src2");
        let res = migrate_dir_safe(&src, &sibling_dst).unwrap();
        assert!(!res.skipped_same);
    }

    #[test]
    fn migrate_dir_safe_copies_tree_and_skips_sqlite_lock_files() {
        let tmp = TempDirGuard::new("migrate_copy");
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        std::fs::create_dir_all(src.join("cache").join("ab")).unwrap();

        std::fs::write(src.join("cinema.db"), b"sqlite-main-bytes").unwrap();
        std::fs::write(src.join("cinema.db-wal"), b"wal-transient").unwrap();
        std::fs::write(src.join("cinema.db-shm"), b"shm-transient").unwrap();
        std::fs::write(src.join("cache").join("ab").join("item.webp"), b"1234567890").unwrap();

        let summary = migrate_dir_safe(&src, &dst).unwrap();
        assert!(!summary.skipped_same);
        assert_eq!(summary.copied_files, 2);
        assert_eq!(summary.copied_bytes, 17 + 10);
        assert!(summary.warnings.is_empty());

        // Destination has real files and skipped WAL/SHM
        assert_eq!(std::fs::read(dst.join("cinema.db")).unwrap(), b"sqlite-main-bytes");
        assert_eq!(
            std::fs::read(dst.join("cache").join("ab").join("item.webp")).unwrap(),
            b"1234567890"
        );
        assert!(!dst.join("cinema.db-wal").exists());
        assert!(!dst.join("cinema.db-shm").exists());

        // Source remains untouched
        assert!(src.join("cinema.db").is_file());
    }

    #[test]
    fn measure_dir_bytes_respects_max_depth() {
        let tmp = TempDirGuard::new("measure");
        let root = tmp.path();
        std::fs::write(root.join("top.bin"), vec![0u8; 100]).unwrap();
        std::fs::create_dir_all(root.join("l1").join("l2")).unwrap();
        std::fs::write(root.join("l1").join("mid.bin"), vec![0u8; 250]).unwrap();
        std::fs::write(root.join("l1").join("l2").join("deep.bin"), vec![0u8; 400]).unwrap();

        assert_eq!(measure_dir_bytes(root, 0), 100);
        assert_eq!(measure_dir_bytes(root, 1), 350);
        assert_eq!(measure_dir_bytes(root, 2), 750);
        assert_eq!(measure_dir_bytes(&root.join("nonexistent"), 4), 0);
    }

    #[test]
    fn resolve_effective_paths_flags_restart_only_when_data_root_differs() {
        let tmp = TempDirGuard::new("effective");
        let active = tmp.path().join("active");
        let next = tmp.path().join("next");
        std::fs::create_dir_all(&active).unwrap();

        let cfg_same = StoragePathsConfig {
            data_root: active.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let eff_same = resolve_effective_paths(&active, &cfg_same);
        assert!(!eff_same.restart_required_for_db);
        assert_eq!(eff_same.cache_dir, active.join("cache"));
        assert_eq!(eff_same.packs_dir, active);
        assert_eq!(eff_same.torrent_dir, active.join("torrents"));

        let cfg_changed = StoragePathsConfig {
            data_root: next.to_string_lossy().into_owned(),
            cache_dir: tmp.path().join("custom_cache").to_string_lossy().into_owned(),
            packs_dir: String::new(),
            torrent_dir: tmp.path().join("custom_torrents").to_string_lossy().into_owned(),
        };
        let eff_changed = resolve_effective_paths(&active, &cfg_changed);
        assert!(eff_changed.restart_required_for_db);
        assert_eq!(eff_changed.configured_data_root, next);
        assert_eq!(eff_changed.cache_dir, tmp.path().join("custom_cache"));
        assert_eq!(eff_changed.packs_dir, next);
        assert_eq!(eff_changed.torrent_dir, tmp.path().join("custom_torrents"));

        // Empty default config MUST keep cache/packs/torrents strictly inside active_data_root
        // (prevents escaping into read-only $HOME/.local/share on iOS sandboxes).
        let eff_sandbox = resolve_effective_paths(&active, &StoragePathsConfig::default());
        assert!(!eff_sandbox.restart_required_for_db);
        assert_eq!(eff_sandbox.configured_data_root, active);
        assert_eq!(eff_sandbox.cache_dir, active.join("cache"));
        assert_eq!(eff_sandbox.packs_dir, active);
        assert_eq!(eff_sandbox.torrent_dir, active.join("torrents"));
    }
}
