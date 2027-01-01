use std::sync::Arc;

use core_java::{
    JavaArch, JavaRuntimeInfo, SystemMemoryRecommendation, ensure_java_runtime,
    probe_system_memory, scan_java_runtimes_opts,
};
use core_types::{AppError, TaskKind, UiErrorPayload};
use tauri::State;

use crate::state::AppState;

#[tauri::command]
pub async fn scan_local_javas(
    state: State<'_, Arc<AppState>>,
    force_rescan: Option<bool>,
) -> Result<Vec<JavaRuntimeInfo>, UiErrorPayload> {
    let runtimes_dir = state.paths.store_dir.join("runtimes");
    scan_java_runtimes_opts(&state.db, &runtimes_dir, force_rescan.unwrap_or(false))
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn provision_managed_java(
    state: State<'_, Arc<AppState>>,
    required_major: u32,
) -> Result<JavaRuntimeInfo, UiErrorPayload> {
    let runtimes_dir = state.paths.store_dir.join("runtimes");
    let task = state.tasks.create_task(
        format!("下载 Java {required_major}"),
        TaskKind::DownloadAssets,
        1,
        0,
    );
    match ensure_java_runtime(
        &state.net,
        &state.db,
        &runtimes_dir,
        required_major,
        None,
        Some(&task),
    )
    .await
    {
        Ok(rt) => {
            task.mark_completed(format!("Java {} 已就绪", rt.java_version));
            Ok(rt)
        }
        Err(AppError::Canceled) => {
            task.mark_canceled("已取消下载 Java");
            Err(UiErrorPayload::from(AppError::Canceled))
        }
        Err(err) => {
            task.mark_failed(err.to_string());
            Err(UiErrorPayload::from(err))
        }
    }
}

#[tauri::command]
pub async fn get_system_memory_info() -> Result<SystemMemoryRecommendation, UiErrorPayload> {
    tokio::task::spawn_blocking(|| probe_system_memory(JavaArch::host_arch()))
        .await
        .map_err(|e| {
            UiErrorPayload::from(AppError::Internal(format!("读取系统内存信息线程异常: {e}")))
        })
}
