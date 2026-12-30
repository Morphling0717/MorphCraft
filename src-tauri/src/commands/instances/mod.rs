mod fs_ops;

use std::sync::Arc;

use core_db::InstanceRow;
use core_installer::{
    VersionCatalog, create_vanilla_instance_record, ensure_vanilla_files_ready,
    fetch_version_catalog,
};
use core_launcher::{
    CreatedShortcutDto, RunningInstanceInfo, create_desktop_shortcut,
    ensure_default_chinese_options, resolve_game_dir,
};
use core_modplatform::{
    InstallPlatformResourceReq, InstanceModpackMeta, ModrinthClient, PlatformSearchReq,
    PlatformSource, ResourceKind, SearchSortOrder, compatible_loaders_for_instance,
    install_platform_resource, pick_best_version, search_platform_resources,
};
use core_types::{AppError, InstanceLockGuard, SafeJsUint, TaskKind, UiErrorPayload};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use tracing::warn;
use uuid::Uuid;

pub(crate) use self::fs_ops::delete_instance_inner;
use self::fs_ops::open_instance_folder_inner;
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

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInstanceGeekSettingsReq {
    pub instance_id: String,
    pub bound_account_id: Option<String>,
    pub ime_guard_policy: String,
    pub jvm_gc_preset: String,
    pub pre_load_hook: Option<String>,
    pub pre_launch_hook: Option<String>,
    pub wrapper_command: Option<String>,
    pub post_exit_hook: Option<String>,
    pub post_exit_policy: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreateShortcutReq {
    pub instance_id: String,
    pub server_addr: Option<String>,
    pub world_name: Option<String>,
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
    .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn update_instance_settings(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    java_override_path: Option<String>,
    jvm_memory_mode: String,
    jvm_max_mb: Option<u32>,
    extra_jvm_args: Option<String>,
    gpu_preference: String,
) -> Result<(), UiErrorPayload> {
    let clean_mem_mode = jvm_memory_mode.trim();
    if !matches!(clean_mem_mode, "auto" | "manual") {
        return Err(UiErrorPayload::from(AppError::Validation(format!(
            "无效的内存分配模式: {clean_mem_mode}"
        ))));
    }
    if let Some(mb) = jvm_max_mb
        && !(256..=262_144).contains(&mb)
    {
        return Err(UiErrorPayload::from(AppError::Validation(format!(
            "手动最大内存 ({mb} MiB) 超出安全范围 (256 ~ 262144 MiB)"
        ))));
    }
    let clean_gpu = gpu_preference.trim();
    if !matches!(
        clean_gpu,
        "high_performance" | "system" | "system_default" | "integrated"
    ) {
        return Err(UiErrorPayload::from(AppError::Validation(format!(
            "无效的显卡调度策略: {clean_gpu}"
        ))));
    }

    let locks = state.instance_locks.clone();
    locks
        .scope_owner(Uuid::now_v7(), async {
            let _guard = locks.try_acquire(&instance_id, "保存实例运行参数")?;
            state
                .db
                .update_instance_runtime_settings(
                    &instance_id,
                    java_override_path
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty()),
                    clean_mem_mode,
                    jvm_max_mb.map(i64::from),
                    extra_jvm_args
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty()),
                    clean_gpu,
                )
                .await
        })
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn update_instance_geek_settings_cmd(
    state: State<'_, Arc<AppState>>,
    req: UpdateInstanceGeekSettingsReq,
) -> Result<InstanceDto, UiErrorPayload> {
    let ime_policy = match req.ime_guard_policy.trim() {
        "force_en_us" => "force_en",
        other => other,
    };
    if !matches!(ime_policy, "auto" | "force_en" | "off") {
        return Err(UiErrorPayload::from(AppError::Validation(format!(
            "无效的输入法设置: {ime_policy}"
        ))));
    }
    let gc_preset = match req.jvm_gc_preset.trim() {
        "g1gc_tuned" => "g1gc",
        other => other,
    };
    if !matches!(gc_preset, "auto" | "g1gc" | "zgc" | "shenandoah" | "none") {
        return Err(UiErrorPayload::from(AppError::Validation(format!(
            "无效的 JVM GC 预设: {gc_preset}"
        ))));
    }
    let post_policy = req.post_exit_policy.trim();
    if !matches!(post_policy, "always" | "on_success" | "on_crash") {
        return Err(UiErrorPayload::from(AppError::Validation(format!(
            "无效的退出后钩子触发策略: {post_policy}"
        ))));
    }

    let bound_acc = req
        .bound_account_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(aid) = bound_acc
        && state
            .db
            .get_account(aid)
            .await
            .map_err(UiErrorPayload::from)?
            .is_none()
    {
        return Err(UiErrorPayload::from(AppError::Validation(format!(
            "指定的专属绑定账号不存在: {aid}"
        ))));
    }

    let clean_opt = |v: &Option<String>| {
        v.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    };
    let pre_load = clean_opt(&req.pre_load_hook);
    let pre_launch = clean_opt(&req.pre_launch_hook);
    let wrapper = clean_opt(&req.wrapper_command);
    let post_exit = clean_opt(&req.post_exit_hook);

    let locks = state.instance_locks.clone();
    let iid = req.instance_id.clone();
    let updated = locks
        .scope_owner(Uuid::now_v7(), async {
            let _guard = locks.try_acquire(&iid, "保存实例极客与钩子设置")?;
            state
                .db
                .update_instance_geek_settings(
                    &iid,
                    bound_acc,
                    ime_policy,
                    gc_preset,
                    pre_load.as_deref(),
                    pre_launch.as_deref(),
                    wrapper.as_deref(),
                    post_exit.as_deref(),
                    post_policy,
                )
                .await?;
            state
                .db
                .get_instance(&iid)
                .await?
                .ok_or_else(|| AppError::Validation(format!("找不到实例: {iid}")))
        })
        .await
        .map_err(UiErrorPayload::from)?;

    let running = state.processes.list_running();
    Ok(instance_row_to_dto(updated, &running))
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

#[tauri::command]
pub async fn create_instance_desktop_shortcut_cmd(
    state: State<'_, Arc<AppState>>,
    req: CreateShortcutReq,
) -> Result<CreatedShortcutDto, UiErrorPayload> {
    let locks = state.instance_locks.clone();
    let iid = req.instance_id.clone();
    locks
        .scope_owner(Uuid::now_v7(), async {
            let _guard = locks.try_acquire(&iid, "创建桌面快捷方式")?;
            let inst = state
                .db
                .get_instance(&iid)
                .await?
                .ok_or_else(|| AppError::Validation(format!("找不到实例: {iid}")))?;
            let exe = std::env::current_exe()
                .map_err(|e| AppError::io("定位 MorphCraft 可执行文件路径", e))?;

            let inst_id = inst.id.clone();
            let inst_name = inst.name.clone();
            let server = req.server_addr.clone();
            let world = req.world_name.clone();
            let created = tokio::task::spawn_blocking(move || {
                create_desktop_shortcut(
                    &exe,
                    &inst_id,
                    &inst_name,
                    server.as_deref(),
                    world.as_deref(),
                )
            })
            .await
            .map_err(|e| AppError::Internal(format!("创建桌面快捷方式线程异常: {e}")))??;

            let _ = state
                .db
                .append_instance_registered_shortcut(&inst.id, &created.shortcut_path)
                .await;
            Ok::<_, AppError>(created)
        })
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn install_recommended_ime_mod_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<String, UiErrorPayload> {
    let inst = state
        .db
        .get_instance(&instance_id)
        .await
        .map_err(UiErrorPayload::from)?
        .ok_or_else(|| {
            UiErrorPayload::from(AppError::Validation(format!("找不到实例: {instance_id}")))
        })?;
    if inst.primary_loader.eq_ignore_ascii_case("vanilla") {
        return Err(UiErrorPayload::from(AppError::Validation(
            "当前为原版，无法安装 Mod（原版会自动切换英文输入法）。".to_string(),
        )));
    }

    let cf_key = state
        .secrets
        .read()
        .curseforge_api_key()
        .map(ToString::to_string);
    let search = search_platform_resources(
        &state.db,
        &state.net,
        cf_key.clone(),
        &PlatformSearchReq {
            platform: PlatformSource::Modrinth,
            kind: ResourceKind::Mod,
            query: "imblocker".to_string(),
            mc_version: Some(inst.mc_version.clone()),
            loader: Some(inst.primary_loader.clone()),
            sort: SearchSortOrder::Relevance,
            offset: 0,
            limit: 6,
            target_instance_id: Some(inst.id.clone()),
        },
    )
    .await
    .map_err(UiErrorPayload::from)?;

    let chosen = search
        .items
        .iter()
        .find(|i| i.slug.eq_ignore_ascii_case("imblocker"))
        .or_else(|| search.items.first())
        .ok_or_else(|| {
            UiErrorPayload::from(AppError::Validation(format!(
                "暂未找到适配 MC {} ({}) 的 IMBlocker，将自动使用启动器输入法切换。",
                inst.mc_version, inst.primary_loader
            )))
        })?;

    let compat_loaders = compatible_loaders_for_instance(&inst.mc_version, &inst.primary_loader);
    let versions = ModrinthClient::new(&state.net)
        .get_project_versions(&chosen.project_id, Some(&inst.mc_version), &compat_loaders)
        .await
        .map_err(UiErrorPayload::from)?;
    let ver = pick_best_version(versions, &compat_loaders).ok_or_else(|| {
        UiErrorPayload::from(AppError::Validation(format!(
            "IMBlocker 暂未发布适配 MC {} ({}) 的构建。",
            inst.mc_version, inst.primary_loader
        )))
    })?;

    let game_dir = resolve_game_dir(&state.paths, &inst);
    let procs_clone = state.processes.clone();
    let task = state.tasks.create_task(
        format!("安装输入法修复模组：{}", chosen.title),
        TaskKind::DownloadAssets,
        1,
        0,
    );

    let locks = state.instance_locks.clone();
    let iid = inst.id.clone();
    let report = Box::pin(locks.scope_owner(Uuid::now_v7(), async {
        let _guard = locks.try_acquire(&iid, "安装输入法修复模组")?;
        let is_running = state.processes.is_running(&iid);
        Box::pin(install_platform_resource(
            &state.db,
            &state.paths,
            &state.net,
            &state.blocked_downloads,
            &state.instance_locks,
            Arc::new(move |id| procs_clone.is_running(id)),
            cf_key,
            &InstallPlatformResourceReq {
                instance_id: iid.clone(),
                platform: PlatformSource::Modrinth,
                kind: ResourceKind::Mod,
                project_id: chosen.project_id.clone(),
                version_id: ver.version_id.clone(),
                include_dependencies: true,
                replace_existing_relative_path: None,
            },
            &game_dir,
            is_running,
            Some(&task),
        ))
        .await
    }))
    .await;

    match report {
        Ok(_r) => {
            task.mark_completed(format!("已安装 {}", chosen.title));
            Ok(format!("已安装 {}。", chosen.title))
        }
        Err(AppError::Canceled) => {
            task.mark_canceled("已取消安装");
            Err(UiErrorPayload::from(AppError::Canceled))
        }
        Err(e) => {
            task.mark_failed(e.to_string());
            Err(UiErrorPayload::from(e))
        }
    }
}
