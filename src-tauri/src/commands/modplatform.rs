use std::path::Path;
use std::sync::Arc;

use core_launcher::resolve_game_dir;
use core_modplatform::{
    BlockedDownloadSessionDto, CurseForgeClient, ExecuteModpackUpdateReq, InstallModpackReq,
    InstallModpackResultDto, InstallPlatformResourceReportDto, InstallPlatformResourceReq,
    InstanceModpackUpdateCheckDto, LocalModpackInspectionDto, ModpackUpdatePlanDto,
    ModpackUpdateResultDto, ModrinthClient, PlatformSearchReq, PlatformSearchResultDto,
    PlatformSource, PlatformVersionDto, PreviewModpackUpdateReq, ResourceInstallPlanDto,
    ResourceKind, check_instance_modpack_updates, compatible_loaders_for_instance,
    execute_modpack_in_place_update, install_modpack_as_instance, install_platform_resource,
    parse_modpack_archive, preview_modpack_update, resolve_resource_install_plan,
    search_platform_resources,
};
use core_types::{AppError, CredentialStatusSummary, TaskKind, UiErrorPayload, unix_timestamp_ms};
use tauri::State;
use uuid::Uuid;

use crate::state::AppState;

const CF_API_KEY_SECRET_KEY: &str = "secret_override:curseforge_api_key";

fn current_cf_api_key(state: &AppState) -> Option<String> {
    state
        .secrets
        .read()
        .curseforge_api_key()
        .map(ToString::to_string)
}

#[tauri::command]
pub async fn search_modplatform_cmd(
    state: State<'_, Arc<AppState>>,
    req: PlatformSearchReq,
) -> Result<PlatformSearchResultDto, UiErrorPayload> {
    let cf_key = current_cf_api_key(&state);
    Box::pin(search_platform_resources(
        &state.db, &state.net, cf_key, &req,
    ))
    .await
    .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn get_platform_project_versions_cmd(
    state: State<'_, Arc<AppState>>,
    platform: PlatformSource,
    project_id: String,
    mc_version: Option<String>,
    loader: Option<String>,
) -> Result<Vec<PlatformVersionDto>, UiErrorPayload> {
    let loaders = loader
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|l| compatible_loaders_for_instance(mc_version.as_deref().unwrap_or(""), l))
        .unwrap_or_default();

    let res = match platform {
        PlatformSource::Modrinth => {
            let mr = ModrinthClient::new(&state.net);
            mr.get_project_versions(&project_id, mc_version.as_deref(), &loaders)
                .await
        }
        PlatformSource::CurseForge => {
            let numeric_id: u64 = project_id.parse().map_err(|_| {
                UiErrorPayload::from(AppError::Validation(format!(
                    "无效的 CurseForge 项目 ID: {project_id}"
                )))
            })?;
            let cf = CurseForgeClient::new(&state.net, current_cf_api_key(&state));
            cf.get_mod_files(numeric_id, mc_version.as_deref(), &loaders)
                .await
        }
    };
    res.map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn preview_resource_install_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    platform: PlatformSource,
    kind: ResourceKind,
    project_id: String,
    version_id: String,
    include_dependencies: bool,
) -> Result<ResourceInstallPlanDto, UiErrorPayload> {
    let cf_key = current_cf_api_key(&state);
    let graph = Box::pin(resolve_resource_install_plan(
        &state.db,
        &state.net,
        cf_key,
        &instance_id,
        platform,
        kind,
        &project_id,
        &version_id,
        include_dependencies,
    ))
    .await
    .map_err(UiErrorPayload::from)?;
    Ok(graph.plan)
}

#[tauri::command]
pub async fn install_platform_resource_cmd(
    state: State<'_, Arc<AppState>>,
    req: InstallPlatformResourceReq,
) -> Result<InstallPlatformResourceReportDto, UiErrorPayload> {
    let inst = state
        .db
        .get_instance(&req.instance_id)
        .await
        .map_err(UiErrorPayload::from)?
        .ok_or_else(|| {
            UiErrorPayload::from(AppError::Validation(format!(
                "未找到目标实例: {}",
                req.instance_id
            )))
        })?;
    let game_dir = resolve_game_dir(&state.paths, &inst);

    let task_node = state.tasks.create_task(
        format!("安装在线资源 -> {}", inst.name),
        TaskKind::DownloadAssets,
        1,
        0,
    );

    let locks = state.instance_locks.clone();
    let procs = state.processes.clone();
    let is_running_fn: Arc<dyn Fn(&str) -> bool + Send + Sync> =
        Arc::new(move |id: &str| procs.is_running(id));
    let cf_key = current_cf_api_key(&state);
    let res = Box::pin(locks.scope_owner(Uuid::now_v7(), async {
        let _guard = locks.try_acquire(&req.instance_id, "安装在线模组/资源并补齐前置")?;
        let is_running = state.processes.is_running(&req.instance_id);
        Box::pin(install_platform_resource(
            &state.db,
            &state.paths,
            &state.net,
            &state.blocked_downloads,
            &state.instance_locks,
            is_running_fn,
            cf_key,
            &req,
            &game_dir,
            is_running,
            Some(&task_node),
        ))
        .await
    }))
    .await;

    match &res {
        Ok(report) => {
            let blocked_suffix = if report.blocked_session_id.is_some() {
                format!(
                    "（另有 {} 项 CurseForge 受限资源等待浏览器捕获）",
                    report.blocked_items.len()
                )
            } else {
                String::new()
            };
            task_node.mark_completed(format!(
                "安装完成：成功 {} 项，已装跳过 {} 项，待退出生效 {} 项{blocked_suffix}",
                report.installed_count, report.skipped_already_installed, report.queued_for_exit
            ));
        }
        Err(AppError::Canceled) => task_node.mark_canceled("已取消安装"),
        Err(err) => task_node.mark_failed(err.to_string()),
    }

    res.map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn set_instance_file_lock_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    relative_path: String,
    locked: bool,
) -> Result<bool, UiErrorPayload> {
    let locks = state.instance_locks.clone();
    locks
        .scope_owner(Uuid::now_v7(), async {
            let _guard = locks.try_acquire(&instance_id, "切换随包资源版本锁")?;
            state
                .db
                .set_instance_file_version_locked(
                    &instance_id,
                    &relative_path,
                    locked,
                    unix_timestamp_ms() as i64,
                )
                .await
        })
        .await
        .map_err(UiErrorPayload::from)
}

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
    state: State<'_, Arc<AppState>>,
    req: InstallModpackReq,
) -> Result<InstallModpackResultDto, UiErrorPayload> {
    let title = req
        .instance_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|n| format!("部署整合包：{n}"))
        .unwrap_or_else(|| "部署整合包为独立实例".to_string());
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
            let blocked_suffix = if report.blocked_session_id.is_some() {
                format!("，{} 项受限文件待捕获", report.blocked_items.len())
            } else {
                String::new()
            };
            task_node.mark_completed(format!(
                "整合包「{}」安装完成（{} 个 Mod，{} 个配置文件{blocked_suffix}）",
                report.instance_name, report.installed_cas_files, report.extracted_overrides
            ));
        }
        Err(AppError::Canceled) => task_node.mark_canceled("已取消整合包部署"),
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
            let blocked_suffix = if report.blocked_session_id.is_some() {
                format!("，{} 项受限文件待捕获", report.blocked_items.len())
            } else {
                String::new()
            };
            task_node.mark_completed(format!(
                "已升级至 {}（保留自加 {} 项、保留修改配置 {} 项，存档零触碰{blocked_suffix}）",
                report.applied_version,
                report.user_files_preserved,
                report.overrides_preserved_user
            ));
        }
        Err(AppError::Canceled) => task_node.mark_canceled("已取消整合包升级"),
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

#[tauri::command]
pub async fn set_runtime_curseforge_api_key_cmd(
    state: State<'_, Arc<AppState>>,
    api_key: Option<String>,
) -> Result<CredentialStatusSummary, UiErrorPayload> {
    let cleaned = api_key
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    match cleaned.as_deref() {
        Some(key) => state
            .vault
            .set_secret_async(CF_API_KEY_SECRET_KEY, key)
            .await
            .map_err(UiErrorPayload::from)?,
        None => state
            .vault
            .delete_secret_async(CF_API_KEY_SECRET_KEY)
            .await
            .map_err(UiErrorPayload::from)?,
    }

    let summary = {
        let mut guard = state.secrets.write();
        guard.set_runtime_curseforge_api_key(cleaned);
        guard.status_summary()
    };
    Ok(summary)
}
