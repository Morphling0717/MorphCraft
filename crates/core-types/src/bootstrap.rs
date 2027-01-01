use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use specta::Type;
use tracing::warn;

use crate::error::{AppError, AppResult};

pub const APP_NAME: &str = "MorphCraft";
pub const BUNDLE_IDENTIFIER: &str = "org.morphcraft.launcher";
pub const PORTABLE_FLAG_NAME: &str = "portable.flag";
pub const PORTABLE_DATA_DIR_NAME: &str = "launcher_data";
pub const BOOTSTRAP_FILE_NAME: &str = "bootstrap.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LaunchStorageMode {
    Portable,
    SystemStandard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ProxyMode {
    #[default]
    AutoDetectAndBypassDeadLocal,
    System,
    Direct,
    Custom,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", default)]
pub struct NetworkProxyConfig {
    pub mode: ProxyMode,
    pub url: Option<String>,
}

fn redact_proxy_url_credentials(raw: &str) -> String {
    if let Some((scheme, after_scheme)) = raw.split_once("://") {
        let authority_end = after_scheme
            .find(['/', '?', '#'])
            .unwrap_or(after_scheme.len());
        let authority = &after_scheme[..authority_end];
        if let Some(at_pos) = authority.rfind('@') {
            return format!("{scheme}://[REDACTED]@{}", &after_scheme[at_pos + 1..]);
        }
        return raw.to_string();
    }
    let authority_end = raw.find(['/', '?', '#']).unwrap_or(raw.len());
    let authority = &raw[..authority_end];
    if let Some(at_pos) = authority.rfind('@') {
        return format!("[REDACTED]@{}", &raw[at_pos + 1..]);
    }
    raw.to_string()
}

impl std::fmt::Debug for NetworkProxyConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let masked_url = self.url.as_deref().map(redact_proxy_url_credentials);
        f.debug_struct("NetworkProxyConfig")
            .field("mode", &self.mode)
            .field("url", &masked_url)
            .finish()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", default)]
pub struct UiPerformanceConfig {
    pub disable_gpu_accel: bool,
    pub reduced_motion: bool,
}

/// Pre-DB bootstrap configuration stored atomically in `<bootstrap_root>/bootstrap.json`.
/// Exists specifically to resolve `custom_data_dir`, early proxy settings, and GPU fallback
/// *before* mounting `db.sqlite`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", default)]
pub struct BootstrapConfig {
    pub schema_version: u32,
    pub custom_data_dir: Option<String>,
    pub network_proxy: NetworkProxyConfig,
    pub ui_performance: UiPerformanceConfig,
}

impl Default for BootstrapConfig {
    fn default() -> Self {
        Self {
            schema_version: 1,
            custom_data_dir: None,
            network_proxy: NetworkProxyConfig::default(),
            ui_performance: UiPerformanceConfig::default(),
        }
    }
}

/// Resolved two-stage runtime layout.
#[derive(Debug, Clone)]
pub struct ResolvedAppPaths {
    pub mode: LaunchStorageMode,
    pub exe_dir: PathBuf,
    pub bootstrap_dir: PathBuf,
    pub bootstrap_file: PathBuf,
    pub data_dir: PathBuf,
    pub canonical_data_dir: PathBuf,
    pub db_file: PathBuf,
    pub logs_dir: PathBuf,
    pub backups_dir: PathBuf,
    pub store_dir: PathBuf,
    pub instances_dir: PathBuf,
    pub bootstrap_config: BootstrapConfig,
}

impl ResolvedAppPaths {
    /// Two-stage initialization matching `SPECIFICATION.md` §4.1:
    /// Stage 1: Detect Portable Mode (`portable.flag`, existing `launcher_data/`, or writable non-protected Windows dir).
    /// Stage 2: Load `bootstrap.json` and honor optional `custom_data_dir` redirection.
    pub fn resolve_from_exe(exe_path: &Path) -> AppResult<Self> {
        let exe_dir = exe_path
            .parent()
            .ok_or_else(|| AppError::InvalidPath {
                path: exe_path.display().to_string(),
                reason: "可执行文件缺少父目录".to_string(),
            })?
            .to_path_buf();
        let exe_dir = dunce::simplified(&exe_dir).to_path_buf();

        let (mode, bootstrap_dir) = detect_bootstrap_root(&exe_dir)?;
        let bootstrap_file = bootstrap_dir.join(BOOTSTRAP_FILE_NAME);
        let bootstrap_config = load_or_create_bootstrap(&bootstrap_file)?;

        let raw_data_dir = match bootstrap_config
            .custom_data_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(custom) => {
                let p = PathBuf::from(custom);
                if p.is_relative() { exe_dir.join(p) } else { p }
            }
            None => bootstrap_dir.clone(),
        };

        fs::create_dir_all(&raw_data_dir)
            .map_err(|e| AppError::io(format!("创建数据目录 {}", raw_data_dir.display()), e))?;

        let canonical_data_dir = dunce::canonicalize(&raw_data_dir)
            .unwrap_or_else(|_| dunce::simplified(&raw_data_dir).to_path_buf());

        let db_file = canonical_data_dir.join("db.sqlite");
        let logs_dir = canonical_data_dir.join("logs");
        let backups_dir = canonical_data_dir.join("backups");
        let store_dir = canonical_data_dir.join("store");
        let instances_dir = canonical_data_dir.join("instances");

        for dir in [&logs_dir, &backups_dir, &store_dir, &instances_dir] {
            fs::create_dir_all(dir)
                .map_err(|e| AppError::io(format!("初始化子目录 {}", dir.display()), e))?;
        }

        Ok(Self {
            mode,
            exe_dir,
            bootstrap_dir,
            bootstrap_file,
            data_dir: raw_data_dir,
            canonical_data_dir,
            db_file,
            logs_dir,
            backups_dir,
            store_dir,
            instances_dir,
            bootstrap_config,
        })
    }

    pub fn resolve_current() -> AppResult<Self> {
        let exe_path =
            std::env::current_exe().map_err(|e| AppError::io("获取当前可执行文件路径", e))?;
        Self::resolve_from_exe(&exe_path)
    }
}

fn detect_bootstrap_root(exe_dir: &Path) -> AppResult<(LaunchStorageMode, PathBuf)> {
    let portable_flag = exe_dir.join(PORTABLE_FLAG_NAME);
    let portable_data = exe_dir.join(PORTABLE_DATA_DIR_NAME);

    if portable_flag.exists() || portable_data.is_dir() {
        return Ok((LaunchStorageMode::Portable, portable_data));
    }

    // On Windows outside protected/managed system, per-user installer, or temp directories,
    // prefer portable mode if writable.
    if cfg!(target_os = "windows")
        && !is_windows_protected_dir(exe_dir)
        && !has_windows_uninstaller_sibling(exe_dir)
        && is_dir_writable(exe_dir)
    {
        return Ok((LaunchStorageMode::Portable, portable_data));
    }

    let proj = ProjectDirs::from("org", "morphcraft", APP_NAME)
        .ok_or_else(|| AppError::Internal("无法解析操作系统标准应用数据目录".to_string()))?;
    Ok((
        LaunchStorageMode::SystemStandard,
        dunce::simplified(proj.data_dir()).to_path_buf(),
    ))
}

fn is_windows_protected_dir(dir: &Path) -> bool {
    let mut protected_prefixes: Vec<String> = [
        std::env::var("ProgramFiles").ok(),
        std::env::var("ProgramFiles(x86)").ok(),
        std::env::var("ProgramW6432").ok(),
        std::env::var("ProgramData").ok(),
        std::env::var("SystemRoot").ok(),
        std::env::var("LOCALAPPDATA").ok(),
        std::env::var("APPDATA").ok(),
    ]
    .into_iter()
    .flatten()
    .collect();
    protected_prefixes.push(std::env::temp_dir().to_string_lossy().into_owned());
    is_path_within_protected_prefixes(dir, &protected_prefixes)
}

fn has_windows_uninstaller_sibling(dir: &Path) -> bool {
    ["uninstall.exe", "uninst.exe", "unins000.exe"]
        .iter()
        .any(|name| dir.join(name).is_file())
}

fn is_path_within_protected_prefixes(dir: &Path, prefixes: &[String]) -> bool {
    let norm_dir = dir
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    prefixes.iter().any(|prefix| {
        let p = prefix
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase();
        if p.is_empty() {
            return false;
        }
        norm_dir == p
            || norm_dir
                .strip_prefix(&p)
                .is_some_and(|rest| rest.starts_with('\\'))
    })
}

fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".mc_write_probe_{}.tmp", std::process::id()));
    match File::create(&probe) {
        Ok(f) => {
            drop(f);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn load_or_create_bootstrap(path: &Path) -> AppResult<BootstrapConfig> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| AppError::io(format!("创建引导目录 {}", parent.display()), e))?;
    }

    if path.exists() {
        let raw = fs::read_to_string(path)
            .map_err(|e| AppError::io(format!("读取 {}", path.display()), e))?;
        let trimmed = raw.trim_start_matches('\u{FEFF}');
        match serde_json::from_str::<BootstrapConfig>(trimmed) {
            Ok(cfg) => return Ok(cfg),
            Err(err) => {
                // Quarantine corrupted bootstrap.json instead of hard-crashing startup.
                let quarantine = path.with_extension("json.corrupted");
                let _ = fs::rename(path, &quarantine);
                warn!(
                    error = %err,
                    quarantine = %quarantine.display(),
                    "bootstrap.json corrupted; quarantined and regenerated defaults"
                );
            }
        }
    }

    let default_cfg = BootstrapConfig::default();
    atomic_write_json(path, &default_cfg)?;
    Ok(default_cfg)
}

/// Atomic JSON writer: write `.tmp` -> `sync_all()` -> `rename` with 5x exponential backoff
/// against transient Windows AV / Defender file handle locks.
pub fn atomic_write_json<T: Serialize>(target: &Path, value: &T) -> AppResult<()> {
    let parent = target.parent().ok_or_else(|| AppError::InvalidPath {
        path: target.display().to_string(),
        reason: "缺少父目录".to_string(),
    })?;
    fs::create_dir_all(parent)
        .map_err(|e| AppError::io(format!("创建目录 {}", parent.display()), e))?;

    let payload = serde_json::to_vec_pretty(value)?;
    let tmp_name = format!(
        ".{}.{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config"),
        uuid::Uuid::now_v7()
    );
    let tmp_path = parent.join(tmp_name);

    {
        let mut file = File::create(&tmp_path)
            .map_err(|e| AppError::io(format!("创建临时文件 {}", tmp_path.display()), e))?;
        if let Err(e) = file.write_all(&payload) {
            drop(file);
            let _ = fs::remove_file(&tmp_path);
            return Err(AppError::io(
                format!("写入临时文件 {}", tmp_path.display()),
                e,
            ));
        }
        if let Err(e) = file.sync_all() {
            drop(file);
            let _ = fs::remove_file(&tmp_path);
            return Err(AppError::io(
                format!("刷盘临时文件 {}", tmp_path.display()),
                e,
            ));
        }
    }

    let mut last_err = None;
    for attempt in 0..5u32 {
        match fs::rename(&tmp_path, target) {
            Ok(()) => return Ok(()),
            Err(err) => {
                last_err = Some(err);
                let backoff_ms = 20u64 * (1u64 << attempt);
                std::thread::sleep(Duration::from_millis(backoff_ms));
            }
        }
    }

    let _ = fs::remove_file(&tmp_path);
    Err(AppError::io(
        format!("原子替换目标配置 {}", target.display()),
        last_err.unwrap_or_else(|| std::io::Error::other("unknown rename error")),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_portable_mode_and_persists_bootstrap_atomically() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fake_exe = temp.path().join("morphcraft.exe");
        File::create(&fake_exe).expect("create fake exe");
        File::create(temp.path().join(PORTABLE_FLAG_NAME)).expect("create flag");

        let resolved = ResolvedAppPaths::resolve_from_exe(&fake_exe).expect("resolve");
        assert_eq!(resolved.mode, LaunchStorageMode::Portable);
        assert!(resolved.bootstrap_file.exists());
        assert!(resolved.logs_dir.is_dir());
        assert!(resolved.store_dir.is_dir());
        assert!(resolved.instances_dir.is_dir());

        let mut updated = resolved.bootstrap_config.clone();
        updated.ui_performance.reduced_motion = true;
        atomic_write_json(&resolved.bootstrap_file, &updated).expect("atomic write");

        let reloaded = ResolvedAppPaths::resolve_from_exe(&fake_exe).expect("reload");
        assert!(reloaded.bootstrap_config.ui_performance.reduced_motion);
    }

    #[test]
    fn windows_protected_dir_matches_component_boundaries_only() {
        let prefixes = vec![
            "C:\\Program Files".to_string(),
            "C:\\Program Files (x86)".to_string(),
            "C:\\Windows".to_string(),
            "C:\\Users\\Alice\\AppData\\Local".to_string(),
            "C:\\Users\\Alice\\AppData\\Local\\Temp".to_string(),
        ];
        assert!(is_path_within_protected_prefixes(
            Path::new("C:\\Program Files"),
            &prefixes
        ));
        assert!(is_path_within_protected_prefixes(
            Path::new("c:\\program files\\MorphCraft"),
            &prefixes
        ));
        assert!(is_path_within_protected_prefixes(
            Path::new("C:\\Users\\Alice\\AppData\\Local\\Programs\\MorphCraft"),
            &prefixes
        ));
        assert!(is_path_within_protected_prefixes(
            Path::new("C:\\Users\\Alice\\AppData\\Local\\Temp\\Rar$EXa1234\\MorphCraft"),
            &prefixes
        ));
        assert!(!is_path_within_protected_prefixes(
            Path::new("C:\\Program Files_MC\\MorphCraft"),
            &prefixes
        ));
        assert!(!is_path_within_protected_prefixes(
            Path::new("C:\\Windows_Games\\MorphCraft"),
            &prefixes
        ));
    }

    #[test]
    fn detects_nsis_uninstaller_sibling_and_respects_explicit_portable_flag() {
        let temp = tempfile::tempdir().expect("tempdir");
        assert!(!has_windows_uninstaller_sibling(temp.path()));
        File::create(temp.path().join("uninstall.exe")).expect("create uninstall.exe");
        assert!(has_windows_uninstaller_sibling(temp.path()));

        // Explicit `portable.flag` always overrides managed-dir / uninstaller detection
        let fake_exe = temp.path().join("morphcraft.exe");
        File::create(&fake_exe).expect("create fake exe");
        File::create(temp.path().join(PORTABLE_FLAG_NAME)).expect("create portable flag");
        let resolved = ResolvedAppPaths::resolve_from_exe(&fake_exe).expect("resolve");
        assert_eq!(resolved.mode, LaunchStorageMode::Portable);
    }

    #[test]
    fn bootstrap_partial_json_preserves_custom_data_dir_and_resolves_relative_paths() {
        let temp = tempfile::tempdir().expect("tempdir");
        let fake_exe = temp.path().join("morphcraft.exe");
        File::create(&fake_exe).expect("create fake exe");
        File::create(temp.path().join(PORTABLE_FLAG_NAME)).expect("create flag");

        let boot_dir = temp.path().join(PORTABLE_DATA_DIR_NAME);
        fs::create_dir_all(&boot_dir).unwrap();
        // Partial JSON omitting `networkProxy` and `uiPerformance` must NOT be quarantined!
        fs::write(
            boot_dir.join(BOOTSTRAP_FILE_NAME),
            r#"{"customDataDir": "custom_rel_data"}"#,
        )
        .unwrap();

        let resolved = ResolvedAppPaths::resolve_from_exe(&fake_exe).expect("resolve");
        assert!(!boot_dir.join("bootstrap.json.corrupted").exists());
        assert_eq!(
            resolved.bootstrap_config.custom_data_dir.as_deref(),
            Some("custom_rel_data")
        );
        assert!(resolved.data_dir.ends_with("custom_rel_data"));
        assert!(resolved.data_dir.starts_with(temp.path()));

        let proxy_with_creds = NetworkProxyConfig {
            mode: ProxyMode::Custom,
            url: Some("socks5://proxy_user:superSecret123@127.0.0.1:1080".to_string()),
        };
        let proxy_dbg = format!("{proxy_with_creds:?}");
        assert!(proxy_dbg.contains("socks5://[REDACTED]@127.0.0.1:1080"));
        assert!(!proxy_dbg.contains("proxy_user"));
        assert!(!proxy_dbg.contains("superSecret123"));
    }
}
