pub mod binary_arch;
pub mod discovery;
pub mod probe;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, UNIX_EPOCH};

use core_db::{Database, JavaRuntimeCacheRow};
use core_types::{AppError, AppResult, unix_timestamp_ms};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use specta::Type;

pub use binary_arch::detect_binary_arch;
pub use discovery::{derive_javaw_path, find_java_bins_bounded, is_blacklisted_java_path};
pub use probe::{
    parse_java_major, parse_release_file, probe_java_executable, probe_java_executable_async,
    run_java_version_bounded,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum JavaArch {
    X86_64,
    Aarch64,
    X86,
}

impl JavaArch {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
            Self::X86 => "x86",
        }
    }

    pub const fn is_64bit(self) -> bool {
        matches!(self, Self::X86_64 | Self::Aarch64)
    }

    pub fn from_arch_str(raw: &str) -> Self {
        let lower = raw.trim().trim_matches('"').to_ascii_lowercase();
        if lower.contains("aarch64") || lower.contains("arm64") {
            Self::Aarch64
        } else if matches!(
            lower.as_str(),
            "x86" | "x86_32" | "x86-32" | "x32" | "i386" | "i586" | "i686"
        ) {
            Self::X86
        } else {
            Self::X86_64
        }
    }

    pub const fn host_arch() -> Self {
        if cfg!(target_arch = "aarch64") {
            Self::Aarch64
        } else if cfg!(target_arch = "x86") {
            Self::X86
        } else {
            Self::X86_64
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct JavaRuntimeInfo {
    pub executable_path: String,
    pub javaw_path: String,
    pub java_version: String,
    pub major_version: u32,
    pub arch: JavaArch,
    pub vendor: Option<String>,
    pub is_managed: bool,
}

const JAVA_SCAN_MEMORY_TTL: Duration = Duration::from_secs(120);

type JavaScanSnapshot = (Instant, PathBuf, Vec<JavaRuntimeInfo>);
type JavaStampMap = HashMap<String, (i64, i64)>;

static JAVA_SCAN_CACHE: OnceLock<RwLock<Option<(JavaScanSnapshot, JavaStampMap)>>> =
    OnceLock::new();

fn java_scan_cache() -> &'static RwLock<Option<(JavaScanSnapshot, JavaStampMap)>> {
    JAVA_SCAN_CACHE.get_or_init(|| RwLock::new(None))
}

fn normalize_managed_dir_key(dir: &Path) -> PathBuf {
    dunce::simplified(dir).to_path_buf()
}

pub(crate) fn metadata_file_stamp(meta: &fs::Metadata) -> (i64, i64) {
    let file_size = meta.len() as i64;
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    (file_size, mtime_ms)
}

pub(crate) fn get_warm_java_scan_snapshot(
    managed_runtimes_dir: &Path,
) -> Option<(Vec<JavaRuntimeInfo>, JavaStampMap)> {
    let norm_dir = normalize_managed_dir_key(managed_runtimes_dir);
    let guard = java_scan_cache().read();
    let ((ts, cached_dir, list), stamps) = guard.as_ref()?;
    if ts.elapsed() < JAVA_SCAN_MEMORY_TTL && cached_dir == &norm_dir {
        Some((list.clone(), stamps.clone()))
    } else {
        None
    }
}

/// Clears the 120-second in-memory Java runtime scan snapshot.
pub fn invalidate_java_scan_cache() {
    *java_scan_cache().write() = None;
}

/// Scans managed `store/runtimes/`, environment (`JAVA_HOME`/`PATH`), Windows Registry,
/// and standard system locations with zero subprocess spawning whenever `<java_home>/release`
/// and binary headers are readable, backed by SQLite `java_runtimes_cache` and a 120s memory cache.
pub async fn scan_java_runtimes(
    db: &Database,
    managed_runtimes_dir: &Path,
) -> AppResult<Vec<JavaRuntimeInfo>> {
    scan_java_runtimes_opts(db, managed_runtimes_dir, false).await
}

/// Same as `scan_java_runtimes`, allowing callers to bypass and refresh the 120s in-memory snapshot.
pub async fn scan_java_runtimes_opts(
    db: &Database,
    managed_runtimes_dir: &Path,
    force_rescan: bool,
) -> AppResult<Vec<JavaRuntimeInfo>> {
    let norm_dir = normalize_managed_dir_key(managed_runtimes_dir);
    if !force_rescan {
        let guard = java_scan_cache().read();
        if let Some(((ts, cached_dir, cached_list), _)) = guard.as_ref()
            && ts.elapsed() < JAVA_SCAN_MEMORY_TTL
            && cached_dir == &norm_dir
        {
            return Ok(cached_list.clone());
        }
    }

    let cached_rows = db.list_cached_java_runtimes().await.unwrap_or_default();
    let cached_map: HashMap<String, JavaRuntimeCacheRow> = cached_rows
        .into_iter()
        .map(|r| (r.executable_path.clone(), r))
        .collect();

    let managed_dir = managed_runtimes_dir.to_path_buf();
    let (found, upserts, stamps) = tokio::task::spawn_blocking(move || {
        let candidates = discovery::collect_candidate_java_executables(&managed_dir);
        let mut results = Vec::new();
        let mut to_upsert = Vec::new();
        let mut stamp_map = HashMap::new();
        let now_ms = unix_timestamp_ms() as i64;

        for (exe_path, is_managed) in candidates {
            let normalized = dunce::simplified(&exe_path).to_path_buf();
            let exe_str = normalized.to_string_lossy().to_string();

            let Ok(meta) = fs::metadata(&normalized) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let (file_size, mtime_ms) = metadata_file_stamp(&meta);

            if let Some(hit) = cached_map.get(&exe_str)
                && hit.file_size == file_size
                && hit.mtime_ms == mtime_ms
            {
                stamp_map.insert(hit.executable_path.clone(), (file_size, mtime_ms));
                results.push(JavaRuntimeInfo {
                    executable_path: hit.executable_path.clone(),
                    javaw_path: derive_javaw_path(&normalized),
                    java_version: hit.java_version.clone(),
                    major_version: hit.major_version.max(0) as u32,
                    arch: JavaArch::from_arch_str(&hit.arch),
                    vendor: hit.vendor.clone(),
                    is_managed: hit.is_managed || is_managed,
                });
                continue;
            }

            if let Some(probed) = probe_java_executable(&normalized, is_managed) {
                stamp_map.insert(probed.executable_path.clone(), (file_size, mtime_ms));
                to_upsert.push(JavaRuntimeCacheRow {
                    executable_path: probed.executable_path.clone(),
                    file_size,
                    mtime_ms,
                    java_version: probed.java_version.clone(),
                    major_version: i64::from(probed.major_version),
                    arch: probed.arch.as_str().to_string(),
                    vendor: probed.vendor.clone(),
                    is_managed: probed.is_managed,
                    verified_at: now_ms,
                });
                results.push(probed);
            }
        }

        results.sort_by(|a, b| {
            b.is_managed
                .cmp(&a.is_managed)
                .then_with(|| b.major_version.cmp(&a.major_version))
                .then_with(|| a.executable_path.cmp(&b.executable_path))
        });

        (results, to_upsert, stamp_map)
    })
    .await
    .map_err(|e| AppError::Internal(format!("Java 扫描线程异常: {e}")))?;

    if !upserts.is_empty() {
        let _ = db.upsert_cached_java_runtimes(&upserts).await;
    }

    *java_scan_cache().write() = Some(((Instant::now(), norm_dir, found.clone()), stamps));

    Ok(found)
}
