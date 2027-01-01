pub mod icon_prewarm;

use std::sync::Arc;
use std::time::Duration;

use core_launcher::resolve_game_dir;
use core_storage::{
    CasGcReport, CasStorageStatsDto, ContentDomain, DroppedPathInspection, ImportPathsReport,
    InstanceContentListDto, InstanceSnapshotDto, InstanceSyncReport, MutationResultDto,
    RollbackReportDto, WorldSaveSummaryDto, cancel_pending_mutation,
    compute_and_persist_world_save_sizes, create_instance_snapshot, decouple_instance_file_to_copy,
    delete_instance_snapshot_and_archive, gc_cas_blobs, get_cas_storage_stats,
    import_local_paths_to_instance, inspect_dropped_paths_batch, list_instance_content_dtos,
    list_instance_saves_cached, list_instance_snapshots_dtos, peek_clean_synced_dir_report,
    remove_instance_file, rollback_instance_snapshot, sync_instance_content, toggle_instance_file,
};
use core_types::{AppError, SafeJsUint, TaskKind, UiErrorPayload};
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

pub use self::icon_prewarm::*;
use crate::state::AppState;

pub const INSTANCE_SAVES_UPDATED_EVENT: &str = "morphcraft://instance-saves-updated";

async fn load_instance_and_dir(
    state: &AppState,
    instance_id: &str,
) -> Result<(core_db::InstanceRow, std::path::PathBuf), UiErrorPayload> {
    let inst = state
        .db
        .get_instance(instance_id)
        .await
        .map_err(UiErrorPayload::from)?
        .ok_or_else(|| {
            UiErrorPayload::from(AppError::Validation(format!("未找到实例: {instance_id}")))
        })?;
    let game_dir = resolve_game_dir(&state.paths, &inst);
    Ok((inst, game_dir))
}

#[tauri::command]
pub async fn list_instance_content(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    domain: Option<ContentDomain>,
) -> Result<InstanceContentListDto, UiErrorPayload> {
    let is_running = state.processes.is_running(&instance_id);
    list_instance_content_dtos(&state.db, &state.paths, &instance_id, domain, is_running)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn list_instance_saves_cmd(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<Vec<WorldSaveSummaryDto>, UiErrorPayload> {
    let (_, game_dir) = load_instance_and_dir(&state, &instance_id).await?;
    let saves_dir = game_dir.join("saves");
    let (dtos, pending_size_jobs) = list_instance_saves_cached(&state.db, &instance_id, &saves_dir)
        .await
        .map_err(UiErrorPayload::from)?;

    if !pending_size_jobs.is_empty() {
        let db_bg = state.db.clone();
        let iid_bg = instance_id.clone();
        let app_bg = app.clone();
        tokio::spawn(async move {
            if compute_and_persist_world_save_sizes(&db_bg, &iid_bg, pending_size_jobs).await {
                let _ = app_bg.emit(INSTANCE_SAVES_UPDATED_EVENT, &iid_bg);
            }
        });
    }
    Ok(dtos)
}

#[tauri::command]
pub async fn sync_instance_content_cmd(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<InstanceSyncReport, UiErrorPayload> {
    let (_, game_dir) = load_instance_and_dir(&state, &instance_id).await?;

    // Lock-free `< 0.3 ms` Win32 directory fingerprint fast-skip when mods/resourcepacks/shaderpacks
    // have not changed since the last completed sync!
    let iid_probe = instance_id.clone();
    let gdir_probe = game_dir.clone();
    if let Ok(Some(clean_rep)) =
        tokio::task::spawn_blocking(move || peek_clean_synced_dir_report(&iid_probe, &gdir_probe))
            .await
    {
        return Ok(clean_rep);
    }

    let locks = state.instance_locks.clone();
    let res = Box::pin(locks.scope_owner(Uuid::now_v7(), async {
        let _guard = locks.try_acquire(&instance_id, "同步实例模组与资源目录")?;
        let is_running = state.processes.is_running(&instance_id);
        sync_instance_content(&state.db, &state.paths, &instance_id, &game_dir, is_running).await
    }))
    .await
    .map_err(UiErrorPayload::from)?;

    if res.newly_ingested > 0 || res.removed_records > 0 || res.updated_records > 0 {
        state.visuals.media_summaries.invalidate(&instance_id);
    }
    if res.newly_ingested > 0 {
        spawn_background_icon_backfill(Some(app), &state, instance_id);
    }
    Ok(res)
}

#[tauri::command]
pub async fn inspect_dropped_paths(
    paths: Vec<String>,
) -> Result<Vec<DroppedPathInspection>, UiErrorPayload> {
    inspect_dropped_paths_batch(paths)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn import_local_paths_to_instance_cmd(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    paths: Vec<String>,
) -> Result<ImportPathsReport, UiErrorPayload> {
    let (inst, game_dir) = load_instance_and_dir(&state, &instance_id).await?;

    let total_units = paths.len() as u32;
    let task_node = if total_units >= 5 {
        Some(state.tasks.create_task(
            format!("导入文件到 {}", inst.name),
            TaskKind::VerifyFiles,
            total_units,
            0,
        ))
    } else {
        None
    };

    let owner = Uuid::now_v7();
    let locks = state.instance_locks.clone();
    let res = Box::pin(locks.scope_owner(owner, async {
        let _guard = locks.try_acquire(&instance_id, "导入本地模组/资源文件")?;
        let is_running = state.processes.is_running(&instance_id);
        Box::pin(import_local_paths_to_instance(
            &state.db,
            &state.paths,
            &inst,
            &game_dir,
            paths,
            is_running,
            task_node.clone(),
        ))
        .await
    }))
    .await;

    if let Ok(rep) = &res
        && rep.installed_count + rep.queued_count > 0
    {
        state.visuals.media_summaries.invalidate(&instance_id);
        if let Some(node) = task_node.as_ref() {
            node.set_message("正在加载图标...");
        }
        preseal_instance_icons_bounded(Some(&app), &state, &instance_id, Duration::from_secs(6))
            .await;
    }

    if let Some(node) = task_node.as_ref() {
        match &res {
            Ok(report) => node.mark_completed(format!(
                "完成导入：成功 {} 项，待生效 {} 项，跳过/提示 {} 项",
                report.installed_count,
                report.queued_count,
                report.skipped_count + report.warning_count
            )),
            Err(AppError::Canceled) => node.mark_canceled("已取消导入"),
            Err(err) => node.mark_failed(err.to_string()),
        }
    }

    res.map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn toggle_instance_content_item(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    relative_path: String,
    enabled: bool,
) -> Result<MutationResultDto, UiErrorPayload> {
    let (_, game_dir) = load_instance_and_dir(&state, &instance_id).await?;
    let locks = state.instance_locks.clone();
    let res = Box::pin(locks.scope_owner(Uuid::now_v7(), async {
        let _guard = locks.try_acquire(&instance_id, "切换实例资源启停状态")?;
        let is_running = state.processes.is_running(&instance_id);
        toggle_instance_file(
            &state.db,
            &state.paths,
            &instance_id,
            &game_dir,
            &relative_path,
            enabled,
            is_running,
        )
        .await
    }))
    .await
    .map_err(UiErrorPayload::from)?;
    state.visuals.media_summaries.invalidate(&instance_id);
    Ok(res)
}

#[tauri::command]
pub async fn delete_instance_content_item(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    relative_path: String,
) -> Result<MutationResultDto, UiErrorPayload> {
    let (_, game_dir) = load_instance_and_dir(&state, &instance_id).await?;
    let locks = state.instance_locks.clone();
    let res = Box::pin(locks.scope_owner(Uuid::now_v7(), async {
        let _guard = locks.try_acquire(&instance_id, "删除文件")?;
        let is_running = state.processes.is_running(&instance_id);
        remove_instance_file(
            &state.db,
            &state.paths,
            &instance_id,
            &game_dir,
            &relative_path,
            is_running,
        )
        .await
    }))
    .await
    .map_err(UiErrorPayload::from)?;
    state.visuals.media_summaries.invalidate(&instance_id);
    Ok(res)
}

#[tauri::command]
pub async fn decouple_instance_mod_to_copy(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    relative_path: String,
) -> Result<MutationResultDto, UiErrorPayload> {
    let (_, game_dir) = load_instance_and_dir(&state, &instance_id).await?;
    let locks = state.instance_locks.clone();
    Box::pin(locks.scope_owner(Uuid::now_v7(), async {
        let _guard = locks.try_acquire(&instance_id, "转为独立文件")?;
        let is_running = state.processes.is_running(&instance_id);
        decouple_instance_file_to_copy(
            &state.db,
            &state.paths,
            &instance_id,
            &game_dir,
            &relative_path,
            is_running,
        )
        .await
    }))
    .await
    .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn cancel_pending_mutation_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    mutation_id: SafeJsUint,
) -> Result<bool, UiErrorPayload> {
    let locks = state.instance_locks.clone();
    locks
        .scope_owner(Uuid::now_v7(), async {
            let _guard = locks.try_acquire(&instance_id, "撤销待生效变更")?;
            cancel_pending_mutation(&state.db, &instance_id, mutation_id.get() as i64).await
        })
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn list_instance_snapshots_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<Vec<InstanceSnapshotDto>, UiErrorPayload> {
    list_instance_snapshots_dtos(&state.db, &instance_id)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn create_instance_snapshot_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    label: String,
) -> Result<InstanceSnapshotDto, UiErrorPayload> {
    let (inst, game_dir) = load_instance_and_dir(&state, &instance_id).await?;
    let locks = state.instance_locks.clone();
    Box::pin(locks.scope_owner(Uuid::now_v7(), async {
        let _guard = locks.try_acquire(&instance_id, "创建备份")?;
        let is_running = state.processes.is_running(&instance_id);
        Box::pin(create_instance_snapshot(
            &state.db,
            &state.paths,
            &inst,
            &game_dir,
            &label,
            is_running,
        ))
        .await
    }))
    .await
    .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn rollback_instance_snapshot_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    snapshot_id: String,
) -> Result<RollbackReportDto, UiErrorPayload> {
    let (inst, game_dir) = load_instance_and_dir(&state, &instance_id).await?;
    let locks = state.instance_locks.clone();
    let owner = Uuid::now_v7();

    let res = Box::pin(locks.scope_owner(owner, async {
        let _guard = locks.try_acquire(&instance_id, "恢复备份")?;
        let is_running = state.processes.is_running(&instance_id);
        Box::pin(rollback_instance_snapshot(
            &state.db,
            &state.paths,
            &inst,
            &game_dir,
            &snapshot_id,
            is_running,
        ))
        .await
    }))
    .await
    .map_err(UiErrorPayload::from)?;
    state.visuals.media_summaries.invalidate(&instance_id);
    Ok(res)
}

#[tauri::command]
pub async fn delete_instance_snapshot_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    snapshot_id: String,
) -> Result<bool, UiErrorPayload> {
    let locks = state.instance_locks.clone();
    locks
        .scope_owner(Uuid::now_v7(), async {
            let _guard = locks.try_acquire(&instance_id, "删除备份")?;
            delete_instance_snapshot_and_archive(&state.db, &instance_id, &snapshot_id).await
        })
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn get_cas_storage_stats_cmd(
    state: State<'_, Arc<AppState>>,
) -> Result<CasStorageStatsDto, UiErrorPayload> {
    get_cas_storage_stats(&state.db)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn run_cas_garbage_collection_cmd(
    state: State<'_, Arc<AppState>>,
    aggressive: bool,
) -> Result<CasGcReport, UiErrorPayload> {
    if aggressive {
        if let Some((busy_id, reason)) = state.instance_locks.has_any_active_lock() {
            return Err(UiErrorPayload::from(AppError::InstanceBusy {
                instance_id: busy_id,
                reason: format!("当前有版本正在执行「{reason}」，请等待完成后再清理缓存"),
            }));
        }
        if state
            .db
            .has_running_install_jobs()
            .await
            .map_err(UiErrorPayload::from)?
        {
            return Err(UiErrorPayload::from(AppError::InstanceBusy {
                instance_id: "global".to_string(),
                reason: "当前有安装任务正在进行，请等待完成后再清理缓存".to_string(),
            }));
        }
    }
    let min_age_ms = if aggressive { 0 } else { 10 * 60 * 1000 };
    gc_cas_blobs(&state.db, &state.paths, min_age_ms)
        .await
        .map_err(UiErrorPayload::from)
}
