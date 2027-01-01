//! Managed, SHA-256-verified `EasyTier` sidecar runtime (`no-tun` user-space mesh)
//! and `(pid, start_time_sec)` orphaned daemon self-healing.

mod archive;
mod orphan_guard;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};
use std::time::UNIX_EPOCH;

use core_db::Database;
use core_net::{
    CandidateUrl, DownloadRequest, ExpectedHash, MirrorPreference, NetClient, UpstreamPool,
};
use core_types::{AppError, AppResult, ResolvedAppPaths, SafeJsUint, TaskNode};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::sync::Mutex as AsyncMutex;
use tracing::info;
use uuid::Uuid;

use self::archive::{RuntimeReceipt, compute_sha256_file, extract_verified_easytier_zip};
pub use self::orphan_guard::{
    ActiveDaemonRecord, active_daemon_record_path, cleanup_stale_orphaned_daemons,
    clear_active_daemon_record, clear_active_daemon_record_if_pid, record_active_daemon_pid,
};
use crate::nodes::P2P_CUSTOM_EASYTIER_PATH_KEY;

pub const EASYTIER_VERSION: &str = "v2.7.2";
const MAX_ARCHIVE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_EXTRACTED_BINARY_BYTES: u64 = 128 * 1024 * 1024;

static RUNTIME_INSTALL_LOCK: LazyLock<AsyncMutex<()>> = LazyLock::new(|| AsyncMutex::new(()));

#[derive(Clone)]
struct CachedVerifiedRuntime {
    dir: PathBuf,
    core_stamp: (u64, u64),
    cli_stamp: (u64, u64),
    dto: P2pRuntimeStatusDto,
}

static VERIFIED_RUNTIME_CACHE: OnceLock<RwLock<Option<CachedVerifiedRuntime>>> = OnceLock::new();

fn verified_runtime_cache() -> &'static RwLock<Option<CachedVerifiedRuntime>> {
    VERIFIED_RUNTIME_CACHE.get_or_init(|| RwLock::new(None))
}

fn quick_bin_stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Some((meta.len(), mtime))
}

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

/// Builds the SHA-256-verified mirror cascade for `EasyTier v2.7.2` downloads honoring `MirrorPreference`.
pub fn build_easytier_download_candidates(
    spec: EasyTierArtifactSpec,
    pref: MirrorPreference,
) -> Vec<CandidateUrl> {
    let official_url = format!(
        "https://github.com/EasyTier/EasyTier/releases/download/{EASYTIER_VERSION}/{}",
        spec.asset_name
    );
    let official = CandidateUrl {
        url: official_url.clone(),
        pool: UpstreamPool::Official,
    };
    if pref == MirrorPreference::OfficialOnly {
        return vec![official];
    }

    let mirrors: Vec<CandidateUrl> = [
        "https://ghfast.top/",
        "https://cdn.gh-proxy.org/",
        "https://v6.gh-proxy.org/",
    ]
    .into_iter()
    .map(|prefix| CandidateUrl {
        url: format!("{prefix}{official_url}"),
        pool: UpstreamPool::JavaMirror,
    })
    .collect();

    match pref {
        MirrorPreference::SmartDomestic => {
            let mut out = mirrors;
            out.push(official);
            out
        }
        MirrorPreference::OfficialFirst => {
            let mut out = Vec::with_capacity(1 + mirrors.len());
            out.push(official);
            out.extend(mirrors);
            out
        }
        MirrorPreference::OfficialOnly => vec![official],
    }
}

/// Checks whether a valid EasyTier binary pair is ready (custom override or managed verified dir),
/// offloading filesystem checks to `spawn_blocking` and reusing `(size, mtime_ms)` verified stamp cache.
pub async fn get_runtime_status(
    db: &Database,
    paths: &ResolvedAppPaths,
) -> AppResult<P2pRuntimeStatusDto> {
    let spec = current_platform_spec()?;
    let custom_raw: Option<String> = db
        .get_setting(P2P_CUSTOM_EASYTIER_PATH_KEY)
        .await
        .unwrap_or(None);
    let paths_owned = paths.clone();

    tokio::task::spawn_blocking(move || -> AppResult<P2pRuntimeStatusDto> {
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

        let dir = managed_runtime_dir(&paths_owned, spec);
        let core_p = dir.join(core_binary_name());
        let cli_p = dir.join(cli_binary_name());
        let core_stamp = quick_bin_stamp(&core_p);
        let cli_stamp = quick_bin_stamp(&cli_p);

        if let (Some(cs), Some(cls)) = (core_stamp, cli_stamp)
            && let Some(cached) = verified_runtime_cache().read().as_ref()
            && cached.dir == dir
            && cached.core_stamp == cs
            && cached.cli_stamp == cls
        {
            return Ok(cached.dto.clone());
        }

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
        let ready = core_stamp.is_some() && cli_stamp.is_some() && receipt_valid && companion_ok;

        let dto = P2pRuntimeStatusDto {
            ready,
            version: EASYTIER_VERSION.to_string(),
            platform: spec.platform_tag.to_string(),
            expected_archive_name: spec.asset_name.to_string(),
            using_custom_path: false,
            core_path: ready.then(|| core_p.display().to_string()),
            cli_path: ready.then(|| cli_p.display().to_string()),
            expected_size_bytes: SafeJsUint::new_saturating(spec.expected_size),
        };

        if ready && let (Some(cs), Some(cls)) = (core_stamp, cli_stamp) {
            *verified_runtime_cache().write() = Some(CachedVerifiedRuntime {
                dir,
                core_stamp: cs,
                cli_stamp: cls,
                dto: dto.clone(),
            });
        }

        Ok(dto)
    })
    .await
    .map_err(|e| AppError::Internal(format!("检查联机运行库线程异常: {e}")))?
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
