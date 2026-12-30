//! Managed, SHA-256-verified `EasyTier` sidecar runtime (`no-tun` user-space mesh)
//! and `(pid, start_time_sec)` orphaned daemon self-healing.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use core_db::Database;
use core_net::{
    CandidateUrl, DownloadRequest, ExpectedHash, MirrorPreference, NetClient, UpstreamPool,
};
use core_types::{
    AppError, AppResult, ResolvedAppPaths, SafeJsUint, TaskNode, atomic_write_json,
    unix_timestamp_ms,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use specta::Type;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::sync::Mutex as AsyncMutex;
use tracing::{info, warn};
use uuid::Uuid;

use crate::nodes::P2P_CUSTOM_EASYTIER_PATH_KEY;

pub const EASYTIER_VERSION: &str = "v2.7.2";
const MAX_ARCHIVE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_EXTRACTED_BINARY_BYTES: u64 = 128 * 1024 * 1024;

static RUNTIME_INSTALL_LOCK: LazyLock<AsyncMutex<()>> = LazyLock::new(|| AsyncMutex::new(()));

#[derive(Debug, Clone, Copy)]
pub struct EasyTierArtifactSpec {
    pub platform_tag: &'static str,
    pub asset_name: &'static str,
    pub expected_size: u64,
    pub sha256: &'static str,
}

/// Official `EasyTier v2.7.2` release digests verified directly against GitHub Releases.
pub const EASYTIER_ARTIFACTS: &[EasyTierArtifactSpec] = &[
    EasyTierArtifactSpec {
        platform_tag: "windows-x86_64",
        asset_name: "easytier-windows-x86_64-v2.7.2.zip",
        expected_size: 42_236_689,
        sha256: "db80fa6721df18cd2a11df9a9ee5061fc39d6ce2ffca005f213eb2b5d9c8bc95",
    },
    EasyTierArtifactSpec {
        platform_tag: "windows-arm64",
        asset_name: "easytier-windows-arm64-v2.7.2.zip",
        expected_size: 39_429_424,
        sha256: "f6e7ccc25da79bcf8ee187625016cd0683795f06ee29c47231cc40a4e1ef6370",
    },
    EasyTierArtifactSpec {
        platform_tag: "macos-aarch64",
        asset_name: "easytier-macos-aarch64-v2.7.2.zip",
        expected_size: 39_071_391,
        sha256: "03f862277038030a58b875c2d091a3933727669bc1ad1ec77dda90bd15ccf9ab",
    },
    EasyTierArtifactSpec {
        platform_tag: "macos-x86_64",
        asset_name: "easytier-macos-x86_64-v2.7.2.zip",
        expected_size: 43_180_991,
        sha256: "e9b7faff2c159d5a50d4a14c276f9115931d368df1950e717bca9895276f4797",
    },
    EasyTierArtifactSpec {
        platform_tag: "linux-x86_64",
        asset_name: "easytier-linux-x86_64-v2.7.2.zip",
        expected_size: 32_181_435,
        sha256: "5778924eea15fc83f5019cbc26f578bb7d20e9e597c9306244d3561304b1329f",
    },
    EasyTierArtifactSpec {
        platform_tag: "linux-aarch64",
        asset_name: "easytier-linux-aarch64-v2.7.2.zip",
        expected_size: 26_380_391,
        sha256: "61e122eb92a778f8128629ebf4e606ba9f16adf1ca734e0b8a120cef0cd22234",
    },
];

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct P2pRuntimeStatusDto {
    pub ready: bool,
    pub version: String,
    pub platform: String,
    pub expected_archive_name: String,
    pub using_custom_path: bool,
    pub core_path: Option<String>,
    pub cli_path: Option<String>,
    pub expected_size_bytes: SafeJsUint,
}

#[derive(Debug, Clone)]
pub struct ResolvedEasyTierBinaries {
    pub core_path: PathBuf,
    pub cli_path: Option<PathBuf>,
    pub version: String,
    pub using_custom_path: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeReceipt {
    version: String,
    platform: String,
    archive_sha256: String,
    core_sha256: String,
    cli_sha256: String,
    installed_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveDaemonRecord {
    pub pid: u32,
    pub start_time_sec: u64,
    pub created_at_ms: u64,
}

pub fn current_platform_spec() -> AppResult<EasyTierArtifactSpec> {
    let tag = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x86_64",
        ("windows", "aarch64") => "windows-arm64",
        ("macos", "aarch64") => "macos-aarch64",
        ("macos", "x86_64") => "macos-x86_64",
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-aarch64",
        (os, arch) => {
            return Err(AppError::Validation(format!(
                "当前系统平台 ({os}-{arch}) 暂不支持内置 EasyTier 联机组件，可在高级模式手动指定本地 easytier-core。"
            )));
        }
    };
    EASYTIER_ARTIFACTS
        .iter()
        .copied()
        .find(|s| s.platform_tag == tag)
        .ok_or_else(|| AppError::Internal(format!("未找到平台 {tag} 的 EasyTier 校验表")))
}

pub fn managed_runtime_dir(paths: &ResolvedAppPaths, spec: EasyTierArtifactSpec) -> PathBuf {
    paths
        .store_dir
        .join("runtimes")
        .join("easytier")
        .join(format!("{EASYTIER_VERSION}-{}", spec.platform_tag))
}

pub fn core_binary_name() -> &'static str {
    if cfg!(windows) {
        "easytier-core.exe"
    } else {
        "easytier-core"
    }
}

pub fn cli_binary_name() -> &'static str {
    if cfg!(windows) {
        "easytier-cli.exe"
    } else {
        "easytier-cli"
    }
}

pub fn active_daemon_record_path(paths: &ResolvedAppPaths) -> PathBuf {
    paths
        .store_dir
        .join("caches")
        .join("p2p")
        .join("active_daemon.json")
}

/// Records the live `easytier-core` daemon `(pid, start_time_sec)` so an abrupt crash/power-loss
/// can be safely self-healed on next launch without ever touching unrelated user processes.
pub fn record_active_daemon_pid(paths: &ResolvedAppPaths, pid: u32) {
    let mut sys = System::new();
    let target = Pid::from_u32(pid);
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[target]),
        true,
        ProcessRefreshKind::nothing(),
    );
    let Some(proc_info) = sys.process(target) else {
        return;
    };
    let rec = ActiveDaemonRecord {
        pid,
        start_time_sec: proc_info.start_time(),
        created_at_ms: unix_timestamp_ms(),
    };
    let path = active_daemon_record_path(paths);
    if let Err(err) = atomic_write_json(&path, &rec) {
        warn!(error = %err, "Failed to persist active P2P daemon PID record");
    }
}

pub fn clear_active_daemon_record(paths: &ResolvedAppPaths) {
    clear_active_daemon_record_if_pid(paths, None);
}

/// Removes `active_daemon.json` ONLY when `expected_pid` matches the recorded PID (or `None`),
/// preventing a tearing-down older daemon from erasing a newly spawned room's PID record.
pub fn clear_active_daemon_record_if_pid(paths: &ResolvedAppPaths, expected_pid: Option<u32>) {
    let path = active_daemon_record_path(paths);
    if let Some(pid) = expected_pid
        && let Ok(raw) = fs::read_to_string(&path)
        && let Ok(rec) = serde_json::from_str::<ActiveDaemonRecord>(&raw)
        && rec.pid != pid
    {
        return;
    }
    let _ = fs::remove_file(path);
}

fn sweep_stale_p2p_session_and_staging_dirs(paths: &ResolvedAppPaths) {
    let p2p_cache = paths.store_dir.join("caches").join("p2p");
    if let Ok(entries) = fs::read_dir(&p2p_cache) {
        for entry in entries.flatten() {
            let fname = entry.file_name();
            let name = fname.to_string_lossy();
            if name.starts_with("session-") || name.ends_with(".zip.part") {
                let p = entry.path();
                if p.is_dir() {
                    let _ = fs::remove_dir_all(p);
                } else {
                    let _ = fs::remove_file(p);
                }
            }
        }
    }
    let staging = paths.store_dir.join("caches").join("p2p_staging");
    if staging.is_dir() {
        let _ = fs::remove_dir_all(staging);
    }
}

/// Startup orphan self-healing: kills a lingering `easytier-core` process ONLY if `pid`,
/// `os_start_time_sec`, and executable name match our recorded daemon, then sweeps stale
/// `session-*` config folders (containing old `easytier.toml` secrets) and `p2p_staging/`.
pub fn cleanup_stale_orphaned_daemons(paths: &ResolvedAppPaths) -> u32 {
    let path = active_daemon_record_path(paths);
    let mut cleaned = 0u32;

    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(rec) = serde_json::from_str::<ActiveDaemonRecord>(&raw) {
            let mut sys = System::new();
            let target = Pid::from_u32(rec.pid);
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[target]),
                true,
                ProcessRefreshKind::nothing(),
            );
            if let Some(proc_info) = sys.process(target) {
                let name_lower = proc_info.name().to_string_lossy().to_ascii_lowercase();
                if (rec.start_time_sec == 0
                    || (proc_info.start_time() as i64 - rec.start_time_sec as i64).abs() <= 2)
                    && name_lower.contains("easytier")
                {
                    if proc_info.kill() {
                        cleaned = 1;
                        info!(
                            pid = rec.pid,
                            start_time_sec = rec.start_time_sec,
                            "Cleaned up orphaned easytier-core daemon from prior abrupt exit"
                        );
                    } else {
                        warn!(
                            pid = rec.pid,
                            "Failed to terminate orphaned easytier-core daemon"
                        );
                    }
                }
            }
        }
        let _ = fs::remove_file(&path);
    }

    sweep_stale_p2p_session_and_staging_dirs(paths);
    cleaned
}

/// Builds the SHA-256-verified mirror cascade for `EasyTier v2.7.2` downloads.
pub fn build_easytier_download_candidates(
    spec: EasyTierArtifactSpec,
    pref: MirrorPreference,
) -> Vec<CandidateUrl> {
    let official = format!(
        "https://github.com/EasyTier/EasyTier/releases/download/{EASYTIER_VERSION}/{}",
        spec.asset_name
    );
    let mut out = Vec::with_capacity(4);
    if pref != MirrorPreference::OfficialOnly {
        for prefix in [
            "https://ghfast.top/",
            "https://cdn.gh-proxy.org/",
            "https://v6.gh-proxy.org/",
        ] {
            out.push(CandidateUrl {
                url: format!("{prefix}{official}"),
                pool: UpstreamPool::JavaMirror,
            });
        }
    }
    out.push(CandidateUrl {
        url: official,
        pool: UpstreamPool::Official,
    });
    out
}

/// Checks whether a valid EasyTier binary pair is ready (custom override or managed verified dir).
pub async fn get_runtime_status(
    db: &Database,
    paths: &ResolvedAppPaths,
) -> AppResult<P2pRuntimeStatusDto> {
    let spec = current_platform_spec()?;
    let custom_raw: Option<String> = db
        .get_setting(P2P_CUSTOM_EASYTIER_PATH_KEY)
        .await
        .unwrap_or(None);

    if let Some(custom) = custom_raw
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        let core_p = PathBuf::from(&custom);
        let cli_p = core_p
            .parent()
            .map(|dir| dir.join(cli_binary_name()))
            .filter(|p| p.is_file());
        if core_p.is_file() && cli_p.is_some() {
            return Ok(P2pRuntimeStatusDto {
                ready: true,
                version: "custom".to_string(),
                platform: spec.platform_tag.to_string(),
                expected_archive_name: spec.asset_name.to_string(),
                using_custom_path: true,
                core_path: Some(core_p.display().to_string()),
                cli_path: cli_p.map(|p| p.display().to_string()),
                expected_size_bytes: SafeJsUint::new_saturating(spec.expected_size),
            });
        }
    }

    let dir = managed_runtime_dir(paths, spec);
    let core_p = dir.join(core_binary_name());
    let cli_p = dir.join(cli_binary_name());
    let receipt_p = dir.join(".verified.json");
    let receipt_valid = fs::read_to_string(&receipt_p)
        .ok()
        .and_then(|raw| serde_json::from_str::<RuntimeReceipt>(&raw).ok())
        .is_some_and(|r| {
            r.version == EASYTIER_VERSION
                && r.platform == spec.platform_tag
                && r.archive_sha256.eq_ignore_ascii_case(spec.sha256)
                && !r.core_sha256.is_empty()
                && !r.cli_sha256.is_empty()
        });
    let companion_ok = if cfg!(windows) {
        dir.join("Packet.dll").is_file()
    } else {
        true
    };
    let ready = core_p.is_file() && cli_p.is_file() && receipt_valid && companion_ok;

    Ok(P2pRuntimeStatusDto {
        ready,
        version: EASYTIER_VERSION.to_string(),
        platform: spec.platform_tag.to_string(),
        expected_archive_name: spec.asset_name.to_string(),
        using_custom_path: false,
        core_path: ready.then(|| core_p.display().to_string()),
        cli_path: ready.then(|| cli_p.display().to_string()),
        expected_size_bytes: SafeJsUint::new_saturating(spec.expected_size),
    })
}

pub async fn resolve_ready_binaries(
    db: &Database,
    paths: &ResolvedAppPaths,
) -> AppResult<ResolvedEasyTierBinaries> {
    let status = get_runtime_status(db, paths).await?;
    if !status.ready {
        return Err(AppError::Validation(
            "联机组件尚未就绪，请先下载或导入 EasyTier 组件。".to_string(),
        ));
    }
    let core_path = status
        .core_path
        .map(PathBuf::from)
        .ok_or_else(|| AppError::Internal("EasyTier 主程序路径缺失".to_string()))?;
    let cli_path = status.cli_path.map(PathBuf::from);
    Ok(ResolvedEasyTierBinaries {
        core_path,
        cli_path,
        version: status.version,
        using_custom_path: status.using_custom_path,
    })
}

/// Ensures the managed `EasyTier v2.7.2` runtime is downloaded, SHA-256 verified, and extracted.
pub async fn prepare_easytier_runtime(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    task: Option<&TaskNode>,
) -> AppResult<P2pRuntimeStatusDto> {
    let _install_guard = RUNTIME_INSTALL_LOCK.lock().await;
    let current = get_runtime_status(db, paths).await?;
    if current.ready {
        if let Some(t) = task {
            t.set_message("联机组件已就绪");
        }
        return Ok(current);
    }

    let spec = current_platform_spec()?;
    let cache_dir = paths.store_dir.join("caches").join("p2p");
    fs::create_dir_all(&cache_dir).map_err(|e| AppError::io("创建联机缓存目录", e))?;

    let tmp_zip = cache_dir.join(format!("easytier-{}.zip.part", Uuid::now_v7().simple()));
    struct TempCleanup(PathBuf);
    impl Drop for TempCleanup {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let _cleanup = TempCleanup(tmp_zip.clone());

    if let Some(t) = task {
        t.set_message(format!("正在下载联机组件 EasyTier {EASYTIER_VERSION}..."));
    }

    let req = DownloadRequest {
        candidates: build_easytier_download_candidates(spec, net.mirror_preference()),
        destination: tmp_zip.clone(),
        expected_hash: Some(ExpectedHash::Sha256(spec.sha256.to_string())),
        expected_size: Some(spec.expected_size),
        is_long_tail: false,
    };

    net.download_file(&req, task.map(|t| (t, None))).await?;

    if let Some(t) = task {
        t.set_message("正在校验并解压联机组件...");
    }

    let paths_clone = paths.clone();
    let zip_clone = tmp_zip.clone();
    tokio::task::spawn_blocking(move || {
        extract_verified_easytier_zip(&paths_clone, spec, &zip_clone)
    })
    .await
    .map_err(|e| AppError::Internal(format!("解压联机组件线程异常: {e}")))??;

    info!(
        version = EASYTIER_VERSION,
        platform = spec.platform_tag,
        "Prepared SHA-256 verified EasyTier runtime"
    );
    get_runtime_status(db, paths).await
}

/// Verifies and installs a user-provided local `easytier-*.zip` archive offline.
pub async fn import_local_easytier_archive(
    db: &Database,
    paths: &ResolvedAppPaths,
    archive_path: &Path,
) -> AppResult<P2pRuntimeStatusDto> {
    let _install_guard = RUNTIME_INSTALL_LOCK.lock().await;
    let spec = current_platform_spec()?;
    if !archive_path.is_file() {
        return Err(AppError::Validation(format!(
            "找不到指定的压缩包文件：{}",
            archive_path.display()
        )));
    }
    let meta = fs::metadata(archive_path).map_err(|e| AppError::io("读取压缩包信息", e))?;
    if meta.len() == 0 || meta.len() > MAX_ARCHIVE_BYTES {
        return Err(AppError::Validation(
            "压缩包体积异常（超出 128 MiB 上限或为空文件），请确认选择的是官方 EasyTier 压缩包。"
                .to_string(),
        ));
    }

    let paths_clone = paths.clone();
    let archive_owned = archive_path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let actual_sha = compute_sha256_file(&archive_owned)?;
        if !actual_sha.eq_ignore_ascii_case(spec.sha256) {
            return Err(AppError::Validation(format!(
                "压缩包 SHA-256 校验不匹配。请导入官方 {}（若需使用其他版本，请在高级模式直接指定 easytier-core 路径）。",
                spec.asset_name
            )));
        }
        extract_verified_easytier_zip(&paths_clone, spec, &archive_owned)
    })
    .await
    .map_err(|e| AppError::Internal(format!("导入联机组件线程异常: {e}")))??;

    get_runtime_status(db, paths).await
}

fn compute_sha256_file(path: &Path) -> AppResult<String> {
    let mut f = File::open(path).map_err(|e| AppError::io("打开联机组件包", e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| AppError::io("读取联机组件包", e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn extract_verified_easytier_zip(
    paths: &ResolvedAppPaths,
    spec: EasyTierArtifactSpec,
    archive_path: &Path,
) -> AppResult<()> {
    let target_dir = managed_runtime_dir(paths, spec);
    let parent = target_dir
        .parent()
        .ok_or_else(|| AppError::Internal("无效的联机组件目录".to_string()))?;
    fs::create_dir_all(parent).map_err(|e| AppError::io("创建联机组件目录", e))?;

    let stage_dir = parent.join(format!(".stage-{}", Uuid::now_v7().simple()));
    fs::create_dir_all(&stage_dir).map_err(|e| AppError::io("创建临时解压目录", e))?;
    struct StageGuard(Option<PathBuf>);
    impl Drop for StageGuard {
        fn drop(&mut self) {
            if let Some(d) = self.0.take() {
                let _ = fs::remove_dir_all(d);
            }
        }
    }
    let mut stage_guard = StageGuard(Some(stage_dir.clone()));

    let f = File::open(archive_path).map_err(|e| AppError::io("打开 EasyTier 压缩包", e))?;
    let mut archive = zip::ZipArchive::new(f)
        .map_err(|e| AppError::Validation(format!("EasyTier 压缩包已损坏或格式无效：{e}")))?;

    let core_name = core_binary_name();
    let cli_name = cli_binary_name();
    let mut core_sha256: Option<String> = None;
    let mut cli_sha256: Option<String> = None;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| AppError::Validation(format!("读取压缩包条目失败：{e}")))?;
        if entry.is_dir() {
            continue;
        }
        let file_name = Path::new(entry.name())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();

        let dest_info: Option<(String, Option<bool>)> = if file_name.eq_ignore_ascii_case(core_name)
        {
            Some((core_name.to_string(), Some(true)))
        } else if file_name.eq_ignore_ascii_case(cli_name) {
            Some((cli_name.to_string(), Some(false)))
        } else if cfg!(windows)
            && (file_name.eq_ignore_ascii_case("Packet.dll")
                || file_name.eq_ignore_ascii_case("wintun.dll"))
        {
            Some((file_name.to_string(), None))
        } else {
            None
        };

        let Some((canonical_name, role_flag)) = dest_info else {
            continue;
        };

        if entry.size() > MAX_EXTRACTED_BINARY_BYTES {
            return Err(AppError::Validation(format!(
                "压缩包内文件 {canonical_name} 体积超出 128 MiB 安全限制。"
            )));
        }

        let dst = stage_dir.join(&canonical_name);
        let mut out = File::create(&dst).map_err(|e| AppError::io("写入联机组件文件", e))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        let mut written = 0u64;
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|e| AppError::io("解压联机组件", e))?;
            if n == 0 {
                break;
            }
            written = written.saturating_add(n as u64);
            if written > MAX_EXTRACTED_BINARY_BYTES {
                return Err(AppError::Validation(format!(
                    "解压 {canonical_name} 超出 128 MiB 安全限制。"
                )));
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])
                .map_err(|e| AppError::io("写入联机组件", e))?;
        }
        out.sync_data()
            .map_err(|e| AppError::io("落盘联机组件", e))?;
        drop(out);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&dst)
                .map_err(|e| AppError::io("读取组件权限", e))?
                .permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&dst, perms).map_err(|e| AppError::io("设置组件可执行权限", e))?;
        }

        let digest = hex::encode(hasher.finalize());
        if role_flag == Some(true) {
            core_sha256 = Some(digest);
        } else if role_flag == Some(false) {
            cli_sha256 = Some(digest);
        }
    }

    let (Some(core_sha), Some(cli_sha)) = (core_sha256, cli_sha256) else {
        return Err(AppError::Validation(format!(
            "压缩包内缺少 {core_name} 或 {cli_name}，请确认是否为官方发布包。"
        )));
    };

    let receipt = RuntimeReceipt {
        version: EASYTIER_VERSION.to_string(),
        platform: spec.platform_tag.to_string(),
        archive_sha256: spec.sha256.to_string(),
        core_sha256: core_sha,
        cli_sha256: cli_sha,
        installed_at_ms: unix_timestamp_ms(),
    };
    atomic_write_json(&stage_dir.join(".verified.json"), &receipt)?;

    if target_dir.exists() {
        let _ = fs::remove_dir_all(&target_dir);
    }
    fs::rename(&stage_dir, &target_dir).map_err(|e| AppError::io("激活联机组件目录", e))?;
    stage_guard.0 = None;
    Ok(())
}
