pub mod adoptium_tuna;
pub mod archive;
pub mod mojang;
pub mod selector;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use core_db::Database;
use core_net::NetClient;
use core_types::{AppError, AppResult, TaskNode};
use parking_lot::Mutex as SyncMutex;
use tokio::sync::Mutex as AsyncMutex;
use tracing::{info, warn};
use uuid::Uuid;

use crate::scanner::{JavaArch, JavaRuntimeInfo, probe_java_executable, scan_java_runtimes};

pub use selector::{required_java_major, safe_join_under, select_best_java};

/// Completion sentinel written only after a managed runtime passes full download, extraction,
/// and binary/architecture verification inside its hidden `.staging-*` directory.
pub const MANAGED_RUNTIME_COMPLETE_MARKER: &str = ".morphcraft-complete";

static PROVISION_LOCKS: OnceLock<SyncMutex<HashMap<u32, Arc<AsyncMutex<()>>>>> = OnceLock::new();

fn provision_lock_for_major(major: u32) -> Arc<AsyncMutex<()>> {
    let map = PROVISION_LOCKS.get_or_init(|| SyncMutex::new(HashMap::new()));
    let mut guard = map.lock();
    guard
        .entry(major)
        .or_insert_with(|| Arc::new(AsyncMutex::new(())))
        .clone()
}

pub(crate) struct StagingDirGuard {
    path: Option<PathBuf>,
}

impl StagingDirGuard {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    pub(crate) fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for StagingDirGuard {
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            let _ = fs::remove_dir_all(p);
        }
    }
}

pub(crate) async fn check_not_canceled(task_node: Option<&Arc<TaskNode>>) -> AppResult<()> {
    if let Some(node) = task_node {
        if node.is_canceled() {
            return Err(AppError::Canceled);
        }
        node.checkpoint().await?;
    }
    Ok(())
}

pub(crate) async fn run_cancellable<T, Fut>(
    task_node: Option<&Arc<TaskNode>>,
    fut: Fut,
) -> AppResult<T>
where
    Fut: std::future::Future<Output = AppResult<T>>,
{
    check_not_canceled(task_node).await?;
    if let Some(node) = task_node {
        let tok = node.cancel_token();
        tokio::select! {
            biased;
            () = tok.cancelled() => Err(AppError::Canceled),
            res = fut => res,
        }
    } else {
        fut.await
    }
}

/// Ensures a compatible Java runtime is present locally; if missing, silently provisions a
/// portable runtime into `store/runtimes/` via BMCLAPI-accelerated Mojang Runtime Manifest
/// with automatic Tsinghua TUNA / Adoptium v3 archive fallback.
pub async fn ensure_java_runtime(
    net: &NetClient,
    db: &Database,
    managed_runtimes_dir: &Path,
    required_major: u32,
    override_path: Option<&str>,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<JavaRuntimeInfo> {
    check_not_canceled(task_node).await?;

    if let Some(custom) = override_path.map(str::trim).filter(|s| !s.is_empty()) {
        let custom_owned = custom.to_string();
        let probed = run_cancellable(task_node, async {
            let custom_for_probe = custom_owned.clone();
            tokio::task::spawn_blocking(move || {
                let raw = PathBuf::from(&custom_for_probe);
                let exe_name = if cfg!(target_os = "windows") {
                    "java.exe"
                } else {
                    "java"
                };
                let resolved = if raw.is_dir() {
                    let bin_exe = raw.join("bin").join(exe_name);
                    if bin_exe.is_file() {
                        bin_exe
                    } else {
                        raw.join("Contents").join("Home").join("bin").join(exe_name)
                    }
                } else {
                    raw
                };
                probe_java_executable(&resolved, false)
            })
            .await
            .map_err(|e| AppError::Internal(format!("自定义 Java 探测线程异常: {e}")))
        })
        .await?;

        if let Some(info) = probed {
            return Ok(info);
        }
        return Err(AppError::InvalidPath {
            path: custom.to_string(),
            reason: "指定的自定义 Java 路径不存在或不是有效的 Java 可执行文件（可指向 java.exe 或 JDK 根目录）".to_string(),
        });
    }

    let host_arch = JavaArch::host_arch();
    let existing = run_cancellable(task_node, scan_java_runtimes(db, managed_runtimes_dir)).await?;
    if let Some(hit) = select_best_java(&existing, required_major, host_arch) {
        return Ok(hit.clone());
    }

    // Serialize concurrent provisioning of the same Java major version across instances
    let major_lock = provision_lock_for_major(required_major);
    let _guard = if let Some(node) = task_node {
        let tok = node.cancel_token();
        tokio::select! {
            biased;
            () = tok.cancelled() => return Err(AppError::Canceled),
            guard = major_lock.lock() => guard,
        }
    } else {
        major_lock.lock().await
    };

    check_not_canceled(task_node).await?;

    // Re-check after acquiring the per-major lock in case a peer task just finished provisioning
    let existing_after_lock =
        run_cancellable(task_node, scan_java_runtimes(db, managed_runtimes_dir)).await?;
    if let Some(hit) = select_best_java(&existing_after_lock, required_major, host_arch) {
        return Ok(hit.clone());
    }

    info!(
        required_major,
        ?host_arch,
        "No local Java matching major version; provisioning managed runtime"
    );
    if let Some(node) = task_node {
        node.set_message(format!(
            "正在从国内镜像自动配置便携 Java {required_major} 运行时..."
        ));
    }

    // For Java 8, or Linux Aarch64 (where Mojang omits native ARM64 runtimes), prefer
    // TUNA-accelerated modern Adoptium Temurin first, falling back to Mojang when available.
    let prefer_adoptium_first =
        required_major == 8 || (cfg!(target_os = "linux") && host_arch == JavaArch::Aarch64);

    let provisioned = if prefer_adoptium_first {
        match adoptium_tuna::provision_from_adoptium(
            net,
            managed_runtimes_dir,
            required_major,
            host_arch,
            task_node,
        )
        .await
        {
            Ok(rt) => rt,
            Err(AppError::Canceled) => return Err(AppError::Canceled),
            Err(adopt_err) => {
                check_not_canceled(task_node).await?;
                if mojang::mojang_platform_key(host_arch, required_major).is_none() {
                    return Err(adopt_err);
                }
                warn!(
                    error = %adopt_err,
                    "TUNA/Adoptium Java provision failed; falling back to Mojang runtime manifest"
                );
                mojang::provision_from_mojang_manifest(
                    net,
                    managed_runtimes_dir,
                    required_major,
                    host_arch,
                    task_node,
                )
                .await?
            }
        }
    } else {
        match mojang::provision_from_mojang_manifest(
            net,
            managed_runtimes_dir,
            required_major,
            host_arch,
            task_node,
        )
        .await
        {
            Ok(rt) => rt,
            Err(AppError::Canceled) => return Err(AppError::Canceled),
            Err(mojang_err) => {
                check_not_canceled(task_node).await?;
                warn!(
                    error = %mojang_err,
                    required_major,
                    "Mojang runtime manifest provision failed; falling back to Adoptium archive"
                );
                adoptium_tuna::provision_from_adoptium(
                    net,
                    managed_runtimes_dir,
                    required_major,
                    host_arch,
                    task_node,
                )
                .await?
            }
        }
    };

    // Refresh cache in DB
    let _ = scan_java_runtimes(db, managed_runtimes_dir).await;
    Ok(provisioned)
}

pub(crate) async fn finalize_and_verify_staged_runtime(
    staging_dir: PathBuf,
    target_dir: PathBuf,
    mut staging_guard: StagingDirGuard,
    host_arch: JavaArch,
    required_major: u32,
    source_label: &'static str,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<JavaRuntimeInfo> {
    check_not_canceled(task_node).await?;

    tokio::task::spawn_blocking(move || -> AppResult<JavaRuntimeInfo> {
        let exe_name = if cfg!(target_os = "windows") {
            "java.exe"
        } else {
            "java"
        };
        let staged_java = find_extracted_java_exe(&staging_dir, exe_name).ok_or_else(|| {
            AppError::Internal(format!(
                "{source_label} 准备完成但未在 {} 中找到 {exe_name}",
                staging_dir.display()
            ))
        })?;
        let probed_staged = probe_java_executable(&staged_java, true).ok_or_else(|| {
            AppError::Internal(format!(
                "无法校验托管 Java 可执行文件 {}",
                staged_java.display()
            ))
        })?;
        let expected_arch = selector::target_arch_for_java(host_arch, required_major);
        if probed_staged.arch != expected_arch {
            return Err(AppError::Internal(format!(
                "托管 Java ({source_label}) 架构不匹配 (期望 {expected_arch:?}，实得 {:?})",
                probed_staged.arch
            )));
        }
        if probed_staged.major_version != required_major {
            return Err(AppError::Internal(format!(
                "托管 Java ({source_label}) 主版本不匹配 (期望 Java {required_major}，实得 Java {})",
                probed_staged.major_version
            )));
        }

        fs::write(staging_dir.join(MANAGED_RUNTIME_COMPLETE_MARKER), b"ok")
            .map_err(|e| AppError::io("写入托管 Java 完成标记", e))?;

        commit_staged_runtime_dir(&staging_dir, &target_dir)?;
        staging_guard.disarm();

        let final_java = find_extracted_java_exe(&target_dir, exe_name).ok_or_else(|| {
            AppError::Internal(format!(
                "原子提交后未在 {} 找到 {exe_name}",
                target_dir.display()
            ))
        })?;
        probe_java_executable(&final_java, true).ok_or_else(|| {
            AppError::Internal(format!(
                "无法校验提交后的托管 Java {}",
                final_java.display()
            ))
        })
    })
    .await
    .map_err(|e| AppError::Internal(format!("托管 Java 校验提交线程异常: {e}")))?
}

fn commit_staged_runtime_dir(staging_dir: &Path, final_dir: &Path) -> AppResult<()> {
    if final_dir.exists() {
        let backup = final_dir.with_file_name(format!(
            ".replacing-{}-{}",
            final_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("rt"),
            Uuid::now_v7()
        ));
        if fs::rename(final_dir, &backup).is_ok() {
            if let Err(err) = fs::rename(staging_dir, final_dir) {
                let _ = fs::rename(&backup, final_dir);
                return Err(AppError::io(
                    format!("原子替换托管 Java 目录 {}", final_dir.display()),
                    err,
                ));
            }
            let _ = fs::remove_dir_all(&backup);
            return Ok(());
        }
        let _ = fs::remove_dir_all(final_dir);
    }
    fs::rename(staging_dir, final_dir)
        .map_err(|e| AppError::io(format!("原子提交托管 Java 目录 {}", final_dir.display()), e))
}

fn find_extracted_java_exe(root: &Path, exe_name: &str) -> Option<PathBuf> {
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let direct = dir.join("bin").join(exe_name);
        if direct.is_file() {
            return Some(direct);
        }
        if depth >= 4 {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&dir) {
            for e in entries.flatten() {
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    stack.push((e.path(), depth + 1));
                }
            }
        }
    }
    None
}
