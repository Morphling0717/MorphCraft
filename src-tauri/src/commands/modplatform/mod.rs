pub mod modpacks;

use std::sync::Arc;
use std::time::Duration;

use core_launcher::resolve_game_dir;
use core_modplatform::{
    BatchResourceSelectionItem, InstallBatchPlatformResourcesReq, InstallPlatformResourceReportDto,
    InstallPlatformResourceReq, PlatformSearchReq, PlatformSearchResultDto, PlatformSource,
    PlatformVersionDto, ProjectInspectionDto, ResourceInstallPlanDto, ResourceKind,
    compatible_loaders_for_instance, fetch_mcim_zh_summaries, fetch_project_versions_cached,
    inspect_project_for_instance, install_batch_platform_resources, install_platform_resource,
    persist_mcim_translations, resolve_batch_resource_install_plan, resolve_resource_install_plan,
    search_platform_resources_fast,
};
use core_types::{AppError, CredentialStatusSummary, TaskKind, UiErrorPayload, unix_timestamp_ms};
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

pub use self::modpacks::*;
use crate::commands::storage::preseal_instance_icons_bounded;
use crate::state::AppState;
use crate::visual_assets::catalog_cache::{
    CachedPlatformSearchDto, CatalogEnrichedEventPayload, attach_cached_icon_keys,
    compute_search_cache_key, patch_cached_search_snapshot_translations,
    persisted_mcim_translations_path, read_cached_search_snapshot, warm_catalog_icons_batch,
    write_cached_search_snapshot,
};

const CF_API_KEY_SECRET_KEY: &str = "secret_override:curseforge_api_key";

pub(super) fn current_cf_api_key(state: &AppState) -> Option<String> {
    state
        .secrets
        .read()
        .curseforge_api_key()
        .map(ToString::to_string)
}

#[tauri::command]
pub async fn peek_cached_modplatform_search_cmd(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    req: PlatformSearchReq,
) -> Result<Option<CachedPlatformSearchDto>, UiErrorPayload> {
    let snap = read_cached_search_snapshot(&state.db, &state.paths.store_dir, &req).await;
    if let Some(hit) = &snap {
        let icon_urls: Vec<String> = hit
            .result
            .items
            .iter()
            .filter(|it| it.cached_icon_media_key.is_none())
            .filter_map(|it| it.icon_url.clone())
            .collect();
        if !icon_urls.is_empty() {
            let net = state.net.clone();
            let store_dir = state.paths.store_dir.clone();
            let app_c = app.clone();
            tokio::spawn(async move {
                warm_catalog_icons_batch(Some(app_c), net, store_dir, icon_urls).await;
            });
        }
    }
    Ok(snap)
}

#[tauri::command]
pub async fn search_modplatform_cmd(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    req: PlatformSearchReq,
) -> Result<PlatformSearchResultDto, UiErrorPayload> {
    let cf_key = current_cf_api_key(&state);
    let key_hash = compute_search_cache_key(&state.db, &req).await;
    let (mut result, missing_zh_ids) = Box::pin(search_platform_resources_fast(
        &state.db, &state.net, cf_key, &req,
    ))
    .await
    .map_err(UiErrorPayload::from)?;

    let store_for_snap = state.paths.store_dir.clone();
    let key_for_snap = key_hash.clone();
    let result = tokio::task::spawn_blocking(move || {
        attach_cached_icon_keys(&store_for_snap, &mut result);
        write_cached_search_snapshot(&store_for_snap, &key_for_snap, &result);
        result
    })
    .await
    .map_err(|e| {
        UiErrorPayload::from(AppError::Internal(format!("写入搜索缓存快照线程异常: {e}")))
    })?;

    let uncached_icon_urls: Vec<String> = result
        .items
        .iter()
        .filter(|it| it.cached_icon_media_key.is_none())
        .filter_map(|it| it.icon_url.clone())
        .collect();
    if !uncached_icon_urls.is_empty() {
        let net_c = state.net.clone();
        let store_c = state.paths.store_dir.clone();
        let app_c = app.clone();
        tokio::spawn(async move {
            warm_catalog_icons_batch(Some(app_c), net_c, store_c, uncached_icon_urls).await;
        });
    }

    if !missing_zh_ids.is_empty() {
        let net_c = state.net.clone();
        let paths_c = state.paths.clone();
        let platform = req.platform;
        let app_c = app.clone();
        tokio::spawn(async move {
            let zh_summaries = fetch_mcim_zh_summaries(&net_c, platform, &missing_zh_ids).await;
            if !zh_summaries.is_empty() {
                let paths_w = paths_c.clone();
                let key_w = key_hash.clone();
                let zh_w = zh_summaries.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    persist_mcim_translations(&persisted_mcim_translations_path(&paths_w));
                    patch_cached_search_snapshot_translations(&paths_w.store_dir, &key_w, &zh_w);
                })
                .await;
                let _ = app_c.emit(
                    "morphcraft://catalog-enriched",
                    CatalogEnrichedEventPayload {
                        platform,
                        zh_summaries,
                    },
                );
            }
        });
    }

    Ok(result)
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
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("vanilla"))
        .map(|l| compatible_loaders_for_instance(mc_version.as_deref().unwrap_or(""), l))
        .unwrap_or_default();

    fetch_project_versions_cached(
        &state.net,
        current_cf_api_key(&state),
        platform,
        &project_id,
        mc_version.as_deref(),
        &loaders,
    )
    .await
    .map_err(UiErrorPayload::from)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn inspect_project_for_instance_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: Option<String>,
    platform: PlatformSource,
    kind: ResourceKind,
    project_id: String,
    mc_version: Option<String>,
    loader: Option<String>,
) -> Result<ProjectInspectionDto, UiErrorPayload> {
    Box::pin(inspect_project_for_instance(
        &state.db,
        &state.net,
        current_cf_api_key(&state),
        instance_id.as_deref(),
        platform,
        kind,
        &project_id,
        mc_version.as_deref(),
        loader.as_deref(),
    ))
    .await
    .map_err(UiErrorPayload::from)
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
    app: AppHandle,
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
        format!("安装到 {}", inst.name),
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
            state.visuals.media_summaries.invalidate(&req.instance_id);
            task_node.set_message("正在加载图标...");
            preseal_instance_icons_bounded(
                Some(&app),
                &state,
                &req.instance_id,
                Duration::from_secs(6),
            )
            .await;
            let blocked_suffix = if report.blocked_session_id.is_some() {
                format!("（另有 {} 个文件需手动下载）", report.blocked_items.len())
            } else {
                String::new()
            };
            task_node.mark_completed(format!(
                "安装完成：成功 {} 项，跳过 {} 项，退出后生效 {} 项{blocked_suffix}",
                report.installed_count, report.skipped_already_installed, report.queued_for_exit
            ));
        }
        Err(AppError::Canceled) => task_node.mark_canceled("已取消安装"),
        Err(err) => task_node.mark_failed(err.to_string()),
    }

    res.map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn preview_batch_resource_install_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    kind: ResourceKind,
    items: Vec<BatchResourceSelectionItem>,
    include_dependencies: bool,
) -> Result<ResourceInstallPlanDto, UiErrorPayload> {
    let cf_key = current_cf_api_key(&state);
    let graph = Box::pin(resolve_batch_resource_install_plan(
        &state.db,
        &state.net,
        cf_key,
        &instance_id,
        kind,
        &items,
        include_dependencies,
    ))
    .await
    .map_err(UiErrorPayload::from)?;
    Ok(graph.plan)
}

#[tauri::command]
pub async fn install_batch_platform_resources_cmd(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    req: InstallBatchPlatformResourcesReq,
) -> Result<InstallPlatformResourceReportDto, UiErrorPayload> {
    let inst = state
        .db
        .get_instance(&req.instance_id)
        .await
        .map_err(UiErrorPayload::from)?
        .ok_or_else(|| {
            UiErrorPayload::from(AppError::Validation(format!(
                "未找到目标版本: {}",
                req.instance_id
            )))
        })?;
    let game_dir = resolve_game_dir(&state.paths, &inst);

    let task_node = state.tasks.create_task(
        format!("批量安装到 {}", inst.name),
        TaskKind::DownloadAssets,
        0,
        0,
    );

    let locks = state.instance_locks.clone();
    let procs = state.processes.clone();
    let is_running_fn: Arc<dyn Fn(&str) -> bool + Send + Sync> =
        Arc::new(move |id: &str| procs.is_running(id));
    let cf_key = current_cf_api_key(&state);
    let res = Box::pin(locks.scope_owner(Uuid::now_v7(), async {
        let _guard = locks.try_acquire(&req.instance_id, "批量安装资源并补齐前置")?;
        let is_running = state.processes.is_running(&req.instance_id);
        Box::pin(install_batch_platform_resources(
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
            state.visuals.media_summaries.invalidate(&req.instance_id);
            task_node.set_message("正在加载图标...");
            preseal_instance_icons_bounded(
                Some(&app),
                &state,
                &req.instance_id,
                Duration::from_secs(8),
            )
            .await;
            let blocked_suffix = if report.blocked_session_id.is_some() {
                format!("（另有 {} 个文件需手动下载）", report.blocked_items.len())
            } else {
                String::new()
            };
            task_node.mark_completed(format!(
                "安装完成：成功 {} 项，跳过已有 {} 项{blocked_suffix}",
                report.installed_count, report.skipped_already_installed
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
