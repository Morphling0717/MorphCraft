use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use core_modplatform::{
    BlockedDownloadSessionDto, ExecuteModpackUpdateReq, InstallModpackReq, InstallModpackResultDto,
    InstanceModpackUpdateCheckDto, LocalModpackInspectionDto, ModpackUpdatePlanDto,
    ModpackUpdateResultDto, PreviewModpackUpdateReq, check_instance_modpack_updates,
    execute_modpack_in_place_update, install_modpack_as_instance, parse_modpack_archive,
    preview_modpack_update,
};
use core_types::{AppError, TaskKind, UiErrorPayload};
use tauri::{AppHandle, State};
use uuid::Uuid;

use super::current_cf_api_key;
use crate::commands::storage::preseal_instance_icons_bounded;
use crate::state::AppState;

#[tauri::command]
pub async fn inspect_local_modpack_cmd(
    archive_path: String,
) -> Result<LocalModpackInspectionDto, UiErrorPayload> {
    tokio::task::spawn_blocking(move || {
        let p = Path::new(&archive_path);
        let spec = parse_modpack_archive(p)?;
        Ok::<_, AppError>(spec.to_inspection_dto(p))
    })
    .await
    .map_err(|e| UiErrorPayload::from(AppError::Internal(format!("解析整合包线程异常: {e}"))))?
    .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn install_modpack_as_instance_cmd(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    req: InstallModpackReq,
) -> Result<InstallModpackResultDto, UiErrorPayload> {
    let title = req
        .instance_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|n| format!("安装整合包：{n}"))
        .unwrap_or_else(|| "安装整合包".to_string());
    let task_node = state
        .tasks
        .create_task(title, TaskKind::InstallModpack, 4, 0);
    let cf_key = current_cf_api_key(&state);
    let locks = state.instance_locks.clone();
    let procs = state.processes.clone();
    let is_running_fn: Arc<dyn Fn(&str) -> bool + Send + Sync> =
        Arc::new(move |id: &str| procs.is_running(id));

    let res = Box::pin(locks.scope_owner(Uuid::now_v7(), async {
        Box::pin(install_modpack_as_instance(
            &state.db,
            &state.paths,
            &state.net,
            &state.blocked_downloads,
            &state.instance_locks,
            is_running_fn,
            cf_key,
            &req,
            Some(&task_node),
        ))
        .await
    }))
    .await;

    match &res {
        Ok(report) => {
            task_node.set_message("正在加载图标...");
            preseal_instance_icons_bounded(
                Some(&app),
                &state,
                &report.instance_id,
                Duration::from_secs(18),
            )
            .await;
            let blocked_suffix = if report.blocked_session_id.is_some() {
                format!("，{} 个文件需手动下载", report.blocked_items.len())
            } else {
                String::new()
            };
            task_node.mark_completed(format!(
                "整合包「{}」安装完成（{} 个 Mod，{} 个配置文件{blocked_suffix}）",
                report.instance_name, report.installed_cas_files, report.extracted_overrides
            ));
        }
        Err(AppError::Canceled) => task_node.mark_canceled("已取消安装"),
        Err(err) => task_node.mark_failed(err.to_string()),
    }

    res.map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn check_instance_modpack_updates_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<InstanceModpackUpdateCheckDto, UiErrorPayload> {
    let cf_key = current_cf_api_key(&state);
    check_instance_modpack_updates(&state.db, &state.net, cf_key, &instance_id)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn preview_modpack_update_cmd(
    state: State<'_, Arc<AppState>>,
    req: PreviewModpackUpdateReq,
) -> Result<ModpackUpdatePlanDto, UiErrorPayload> {
    let cf_key = current_cf_api_key(&state);
    Box::pin(preview_modpack_update(
        &state.db,
        &state.paths,
        &state.net,
        cf_key,
        &req,
    ))
    .await
    .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn execute_modpack_update_cmd(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    req: ExecuteModpackUpdateReq,
) -> Result<ModpackUpdateResultDto, UiErrorPayload> {
    let inst_name = state
        .db
        .get_instance(&req.instance_id)
        .await
        .ok()
        .flatten()
        .map(|i| i.name)
        .unwrap_or_else(|| req.instance_id.clone());

    let task_node = state.tasks.create_task(
        format!("更新整合包：{inst_name}"),
        TaskKind::InstallModpack,
        4,
        0,
    );

    let locks = state.instance_locks.clone();
    let procs = state.processes.clone();
    let is_running_fn: Arc<dyn Fn(&str) -> bool + Send + Sync> =
        Arc::new(move |id: &str| procs.is_running(id));
    let cf_key = current_cf_api_key(&state);
    let res = Box::pin(locks.scope_owner(Uuid::now_v7(), async {
        let _guard = locks.try_acquire(&req.instance_id, "更新整合包")?;
        let is_running = state.processes.is_running(&req.instance_id);
        Box::pin(execute_modpack_in_place_update(
            &state.db,
            &state.paths,
            &state.net,
            &state.blocked_downloads,
            &state.instance_locks,
            is_running_fn,
            cf_key,
            &req,
            is_running,
            Some(&task_node),
        ))
        .await
    }))
    .await;

    match &res {
        Ok(report) => {
            task_node.set_message("正在加载图标...");
            preseal_instance_icons_bounded(
                Some(&app),
                &state,
                &req.instance_id,
                Duration::from_secs(15),
            )
            .await;
            let blocked_suffix = if report.blocked_session_id.is_some() {
                format!("（{} 个文件需手动下载）", report.blocked_items.len())
            } else {
                String::new()
            };
            task_node.mark_completed(format!(
                "已更新至 {}{blocked_suffix}",
                report.applied_version
            ));
        }
        Err(AppError::Canceled) => task_node.mark_canceled("已取消更新"),
        Err(err) => task_node.mark_failed(err.to_string()),
    }

    res.map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn get_blocked_downloads_state_cmd(
    state: State<'_, Arc<AppState>>,
    session_id: String,
) -> Result<Option<BlockedDownloadSessionDto>, UiErrorPayload> {
    Ok(state.blocked_downloads.get_session_state(&session_id))
}

#[tauri::command]
pub async fn submit_blocked_download_paths_cmd(
    state: State<'_, Arc<AppState>>,
    session_id: String,
    paths: Vec<String>,
) -> Result<BlockedDownloadSessionDto, UiErrorPayload> {
    state
        .blocked_downloads
        .submit_paths(&session_id, paths)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn cancel_blocked_downloads_cmd(
    state: State<'_, Arc<AppState>>,
    session_id: String,
) -> Result<Option<BlockedDownloadSessionDto>, UiErrorPayload> {
    Ok(state.blocked_downloads.cancel_session(&session_id))
}
