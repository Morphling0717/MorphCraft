mod fs_ops;
pub mod settings;

use std::sync::Arc;

use core_db::InstanceRow;
use core_installer::{
    VersionCatalog, create_vanilla_instance_record, ensure_vanilla_files_ready,
    fetch_version_catalog,
};
use core_launcher::{RunningInstanceInfo, ensure_default_chinese_options, resolve_game_dir};
use core_modplatform::InstanceModpackMeta;
use core_types::{AppError, InstanceLockGuard, SafeJsUint, TaskKind, UiErrorPayload};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Emitter, State};
use tracing::warn;

use self::fs_ops::open_instance_folder_inner;
pub(crate) use self::fs_ops::{delete_instance_inner, open_directory_in_shell};
pub use self::settings::*;
use crate::state::AppState;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstanceDto {
    pub id: String,
    pub name: String,
    pub mc_version: String,
    pub primary_loader: String,
    pub primary_loader_version: Option<String>,
    pub install_stage: String,
    pub java_override_path: Option<String>,
    pub jvm_memory_mode: String,
    pub jvm_max_mb: Option<u32>,
    pub jvm_gc_preset: String,
    pub extra_jvm_args: Option<String>,
    pub gpu_preference: String,
    pub bound_account_id: Option<String>,
    pub ime_guard_policy: String,
    pub pre_load_hook: Option<String>,
    pub pre_launch_hook: Option<String>,
    pub wrapper_command: Option<String>,
    pub post_exit_hook: Option<String>,
    pub post_exit_policy: String,
    pub modpack_meta: Option<InstanceModpackMeta>,
    pub last_exit_abnormal: bool,
    pub last_played_at_ms: Option<SafeJsUint>,
    pub total_playtime_sec: SafeJsUint,
    pub created_at_ms: SafeJsUint,
    pub is_running: bool,
    pub running_pid: Option<u32>,
}

pub(crate) fn instance_row_to_dto(r: InstanceRow, running: &[RunningInstanceInfo]) -> InstanceDto {
    let run_match = running.iter().find(|p| p.instance_id == r.id);
    InstanceDto {
        id: r.id,
        name: r.name,
        mc_version: r.mc_version,
        primary_loader: r.primary_loader,
        primary_loader_version: r.primary_loader_version,
        install_stage: r.install_stage,
        java_override_path: r.java_override_path,
        jvm_memory_mode: r.jvm_memory_mode,
        jvm_max_mb: r.jvm_max_mb.map(|v| v.clamp(0, i64::from(u32::MAX)) as u32),
        jvm_gc_preset: r.jvm_gc_preset,
        extra_jvm_args: r.extra_jvm_args,
        gpu_preference: r.gpu_preference,
        bound_account_id: r.bound_account_id,
        ime_guard_policy: r.ime_guard_policy,
        pre_load_hook: r.pre_load_hook,
        pre_launch_hook: r.pre_launch_hook,
        wrapper_command: r.wrapper_command,
        post_exit_hook: r.post_exit_hook,
        post_exit_policy: r.post_exit_policy,
        modpack_meta: r
            .modpack_meta_json
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok()),
        last_exit_abnormal: r.last_exit_abnormal,
        last_played_at_ms: r
            .last_played_at
            .map(|v| SafeJsUint::new_saturating(v.max(0) as u64)),
        total_playtime_sec: SafeJsUint::new_saturating(r.total_playtime_sec.max(0) as u64),
        created_at_ms: SafeJsUint::new_saturating(r.created_at.max(0) as u64),
        is_running: run_match.is_some(),
        running_pid: run_match.map(|m| m.pid),
    }
}

pub(crate) fn spawn_background_vanilla_install(
    state: Arc<AppState>,
    row: InstanceRow,
) -> Result<(), AppError> {
    let lock_guard = state
        .instance_locks
        .try_acquire(&row.id, "正在下载并安装游戏文件")?;
    spawn_background_vanilla_install_with_guard(state, row, lock_guard)
}

pub(crate) fn spawn_background_vanilla_install_with_guard(
    state: Arc<AppState>,
    row: InstanceRow,
    lock_guard: InstanceLockGuard,
) -> Result<(), AppError> {
    if state.processes.is_running(&row.id) {
        return Err(AppError::InstanceBusy {
            instance_id: row.id,
            reason: "游戏正在运行中，无法同时执行补全安装".to_string(),
        });
    }

    let task_node = state.tasks.create_task(
        format!("下载安装：{} ({})", row.name, row.mc_version),
        TaskKind::DownloadAssets,
        1,
        0,
    );
    task_node.set_message(format!("正在准备下载 Minecraft {}...", row.mc_version));

    tokio::spawn(async move {
        let _lock = lock_guard;
        let _ = state
            .db
            .update_instance_install_stage(&row.id, "installing")
            .await;

        let game_dir = resolve_game_dir(&state.paths, &row);
        if let Err(e) = std::fs::create_dir_all(&game_dir) {
            let err = AppError::io("创建游戏运行目录", e);
            let _ = state
                .db
                .update_instance_install_stage(&row.id, "failed")
                .await;
            task_node.mark_failed(err.to_string());
            return;
        }
        let _ = std::fs::create_dir_all(game_dir.join("server-resource-packs"));
        ensure_default_chinese_options(&game_dir, &row.mc_version);

        match ensure_vanilla_files_ready(
            &state.net,
            &state.db,
            &state.paths,
            &row,
            &game_dir,
            Some(&task_node),
        )
        .await
        {
            Ok(_) => {
                task_node.mark_completed(format!("Minecraft {} 安装完成。", row.mc_version));
            }
            Err(AppError::Canceled) => {
                let _ = state
                    .db
                    .update_instance_install_stage(&row.id, "interrupted")
                    .await;
                task_node.mark_canceled("已取消安装，可随时点击「继续下载」断点续传");
            }
            Err(err) => {
                warn!(instance_id = %row.id, error = %err, "Background Vanilla install failed");
                let _ = state
                    .db
                    .update_instance_install_stage(&row.id, "failed")
                    .await;
                task_node.mark_failed(err.to_string());
            }
        }
    });

    Ok(())
}

#[tauri::command]
pub async fn fetch_minecraft_versions(
    state: State<'_, Arc<AppState>>,
) -> Result<VersionCatalog, UiErrorPayload> {
    fetch_version_catalog(&state.net)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn list_instances(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<InstanceDto>, UiErrorPayload> {
    let rows = state
        .db
        .list_instances()
        .await
        .map_err(UiErrorPayload::from)?;
    let running = state.processes.list_running();
    Ok(rows
        .into_iter()
        .map(|r| instance_row_to_dto(r, &running))
        .collect())
}

#[tauri::command]
pub async fn create_vanilla_instance(
    state: State<'_, Arc<AppState>>,
    name: String,
    mc_version: String,
) -> Result<InstanceDto, UiErrorPayload> {
    let row = create_vanilla_instance_record(&state.db, &state.paths, &name, &mc_version)
        .await
        .map_err(UiErrorPayload::from)?;
    spawn_background_vanilla_install(state.inner().clone(), row.clone())
        .map_err(UiErrorPayload::from)?;
    Ok(instance_row_to_dto(row, &[]))
}

#[tauri::command]
pub async fn install_vanilla_instance(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<(), UiErrorPayload> {
    if state.processes.is_running(&instance_id) {
        return Err(UiErrorPayload::from(AppError::InstanceBusy {
            instance_id,
            reason: "游戏正在运行中，无法同时执行补全安装".to_string(),
        }));
    }
    let row = state
        .db
        .get_instance(&instance_id)
        .await
        .map_err(UiErrorPayload::from)?
        .ok_or_else(|| {
            UiErrorPayload::from(AppError::Validation(format!("找不到实例 {instance_id}")))
        })?;
    spawn_background_vanilla_install(state.inner().clone(), row).map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn delete_instance(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<(), UiErrorPayload> {
    delete_instance_inner(
        &state.db,
        &state.paths,
        &state.processes,
        &state.instance_locks,
        &state.blocked_downloads,
        &instance_id,
    )
    .await
    .map_err(UiErrorPayload::from)?;
    state.visuals.remove_instance_game_dir(&instance_id);
    state.icon_backfill_cooldown_ms.lock().remove(&instance_id);
    state.instance_locks.remove_instance_slot(&instance_id);
    let _ = app.emit("morphcraft://instances-changed", &instance_id);
    Ok(())
}

#[tauri::command]
pub async fn open_instance_folder(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    subfolder: Option<String>,
) -> Result<String, UiErrorPayload> {
    open_instance_folder_inner(state.inner(), &instance_id, subfolder.as_deref())
        .await
        .map_err(UiErrorPayload::from)
}
