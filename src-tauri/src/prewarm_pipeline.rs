use std::sync::Arc;
use std::time::Duration;

use core_auth::prewarm_account_launch_readiness;
use core_installer::{LoaderKind, fetch_loader_versions, fetch_version_catalog};
use core_java::{JavaArch, probe_system_memory, scan_java_runtimes, try_select_warm_cached_java};
use core_launcher::{get_input_guard_status, resolve_game_dir};
use core_modplatform::{
    McmodDictionary, PlatformSearchReq, PlatformSource, ResourceKind, SearchSortOrder,
    load_persisted_mcim_translations, search_platform_resources_fast,
};
use core_p2p::collect_bootstrap_nodes;
use core_storage::{
    compute_and_persist_world_save_sizes, get_cas_storage_stats, list_instance_content_dtos,
    list_instance_saves_cached, list_instance_snapshots_dtos, sync_instance_content,
};
use tauri::{AppHandle, Emitter};
use tracing::info;
use uuid::Uuid;

use crate::commands::components::build_component_dtos;
use crate::commands::storage::{
    INSTANCE_ICONS_UPDATED_EVENT, INSTANCE_SAVES_UPDATED_EVENT, VISUAL_ASSETS_UPDATED_EVENT,
    needs_startup_content_sync, run_instance_icon_backfill,
};
use crate::commands::visuals::{
    list_account_skin_avatars_inner, list_instances_visual_media_inner,
};
use crate::prewarm_coordinator::{
    BLOCKED_SESSION_UPDATED_EVENT, INSTANCES_CHANGED_EVENT, TIER2_PREWARM_READY_EVENT,
    Tier2PrewarmBundleDto,
};
use crate::state::AppState;
use crate::visual_assets::catalog_cache::{
    attach_cached_icon_keys, compute_search_cache_key, persisted_mcim_translations_path,
    read_cached_search_snapshot, warm_catalog_icons_batch, write_cached_search_snapshot,
};
use crate::visual_assets::fallback_items::{
    ensure_official_fallback_items_cache, sealed_fallback_items_path,
};

const ICON_BACKFILL_ALGO_VERSION: u32 = 3;
const CATALOG_SWR_MAX_AGE_MS: u64 = 30 * 60 * 1000;

async fn wait_until_launcher_idle(state: &AppState) {
    while state.processes.running_count() > 0 || state.tasks.has_active_tasks() {
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
}

pub(crate) async fn warm_launch_readiness(state: &AppState, instance_id: Option<&str>) {
    let inst_opt = match instance_id {
        Some(id) => state.db.get_instance(id).await.ok().flatten(),
        None => state
            .db
            .list_instances()
            .await
            .ok()
            .and_then(|v| v.into_iter().next()),
    };
    if let Some(ref inst) = inst_opt {
        let req_major = core_java::required_java_major(&inst.mc_version, None);
        let runtimes_dir = state.paths.store_dir.join("runtimes");
        let _ =
            try_select_warm_cached_java(&state.db, &runtimes_dir, req_major, JavaArch::host_arch())
                .await;
    }

    let acc_opt = if let Some(aid) = inst_opt
        .as_ref()
        .and_then(|i| i.bound_account_id.as_deref())
    {
        state.db.get_account(aid).await.ok().flatten()
    } else {
        state.db.get_default_account().await.ok().flatten()
    };

    if let Some(acc) = acc_opt {
        let ms_cid = state.secrets.read().ms_client_id().map(ToString::to_string);
        let libs_dir = state.paths.store_dir.join("libraries");
        let _ = prewarm_account_launch_readiness(
            &state.net,
            &state.db,
            &state.vault,
            &state.claims,
            &libs_dir,
            ms_cid.as_deref(),
            &acc,
        )
        .await;
    }
}

pub(crate) async fn warm_one_catalog_first_page(
    app: Option<AppHandle>,
    state: &Arc<AppState>,
    platform: PlatformSource,
    kind: ResourceKind,
    target_instance_id: Option<String>,
) {
    let req = PlatformSearchReq {
        platform,
        kind,
        query: String::new(),
        mc_version: None,
        loader: None,
        sort: SearchSortOrder::Relevance,
        offset: 0,
        limit: 20,
        target_instance_id: if kind == ResourceKind::Modpack {
            None
        } else {
            target_instance_id
        },
    };
    if let Some(cached) = read_cached_search_snapshot(&state.db, &state.paths.store_dir, &req).await
        && cached.age_ms.get() < CATALOG_SWR_MAX_AGE_MS
    {
        let missing_icons: Vec<String> = cached
            .result
            .items
            .into_iter()
            .filter(|it| it.cached_icon_media_key.is_none())
            .filter_map(|it| it.icon_url)
            .collect();
        if !missing_icons.is_empty() {
            warm_catalog_icons_batch(
                app,
                state.net.clone(),
                state.paths.store_dir.clone(),
                missing_icons,
            )
            .await;
        }
        return;
    }

    let cf_key = state
        .secrets
        .read()
        .curseforge_api_key()
        .map(ToString::to_string);
    let key_hash = compute_search_cache_key(&state.db, &req).await;
    let Ok((mut res, _)) = Box::pin(search_platform_resources_fast(
        &state.db, &state.net, cf_key, &req,
    ))
    .await
    else {
        return;
    };

    let store_c = state.paths.store_dir.clone();
    let Ok(res) = tokio::task::spawn_blocking(move || {
        attach_cached_icon_keys(&store_c, &mut res);
        write_cached_search_snapshot(&store_c, &key_hash, &res);
        res
    })
    .await
    else {
        return;
    };

    let urls: Vec<String> = res
        .items
        .into_iter()
        .filter(|it| it.cached_icon_media_key.is_none())
        .filter_map(|it| it.icon_url)
        .collect();
    if !urls.is_empty() {
        warm_catalog_icons_batch(app, state.net.clone(), state.paths.store_dir.clone(), urls).await;
    }
}

pub fn spawn_background_runtime_bridges(app: AppHandle, state: Arc<AppState>, is_headless: bool) {
    // 1. Event-driven process lifecycle -> `"morphcraft://instances-changed"` (replaces 3s polling)
    let app_for_proc = app.clone();
    let mut proc_rx = state.processes.subscribe_lifecycle();
    tauri::async_runtime::spawn(async move {
        loop {
            match proc_rx.recv().await {
                Ok(inst_id) => {
                    let _ = app_for_proc.emit(INSTANCES_CHANGED_EVENT, &inst_id);
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let _ = app_for_proc.emit(INSTANCES_CHANGED_EVENT, "");
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    // 2. Event-driven blocked downloads watcher -> `"morphcraft://blocked-session-updated"` (replaces 800ms polling)
    let app_for_blocked = app.clone();
    state
        .blocked_downloads
        .set_on_change_hook(Arc::new(move |session| {
            let _ = app_for_blocked.emit(BLOCKED_SESSION_UPDATED_EVENT, &session);
        }));

    // 3. Off-main-thread startup translation load & stale EasyTier orphan sweep
    let paths_for_mcim = state.paths.clone();
    let p2p_for_clean = state.p2p.clone();
    tauri::async_runtime::spawn(async move {
        let _ = tokio::task::spawn_blocking(move || {
            load_persisted_mcim_translations(&persisted_mcim_translations_path(&paths_for_mcim));
            let cleaned = p2p_for_clean.cleanup_stale_orphaned_daemons();
            if cleaned > 0 {
                info!(
                    cleaned,
                    "Cleaned orphaned EasyTier daemon from previous exit"
                );
            }
        })
        .await;
    });

    if is_headless {
        return;
    }

    // 4. Staggered Smart Prewarm Pipeline (zero preemption during 0..1.6s opening 3D intro!)
    tauri::async_runtime::spawn(async move {
        state
            .prewarm
            .wait_for_intro_or_timeout(Duration::from_millis(2200))
            .await;

        run_tier2_local_serial_prewarm(&app, &state).await;
        run_tier3_paced_remote_prewarm(&app, &state).await;
    });
}

async fn run_tier2_local_serial_prewarm(app: &AppHandle, state: &Arc<AppState>) {
    wait_until_launcher_idle(state).await;
    let _ = tokio::task::spawn_blocking(|| {
        let _ = McmodDictionary::global();
    })
    .await;

    wait_until_launcher_idle(state).await;
    let items_path = sealed_fallback_items_path(&state.paths);
    let had_items = tokio::task::spawn_blocking({
        let p = items_path.clone();
        move || p.is_file()
    })
    .await
    .unwrap_or(true);
    ensure_official_fallback_items_cache(&state.paths, &state.net, &state.visuals).await;
    if !had_items {
        let now_has = tokio::task::spawn_blocking(move || items_path.is_file())
            .await
            .unwrap_or(false);
        if now_has {
            let _ = app.emit(VISUAL_ASSETS_UPDATED_EVENT, ());
        }
    }

    wait_until_launcher_idle(state).await;
    let runtimes_dir = state.paths.store_dir.join("runtimes");
    let java_runtimes = scan_java_runtimes(&state.db, &runtimes_dir)
        .await
        .unwrap_or_default();
    let system_memory = tokio::task::spawn_blocking(|| probe_system_memory(JavaArch::host_arch()))
        .await
        .unwrap_or_else(|_| probe_system_memory(JavaArch::host_arch()));

    wait_until_launcher_idle(state).await;
    let cas_stats = get_cas_storage_stats(&state.db).await.ok();

    wait_until_launcher_idle(state).await;
    let skin_avatars = list_account_skin_avatars_inner(state)
        .await
        .unwrap_or_default();

    wait_until_launcher_idle(state).await;
    let active_inst = state
        .db
        .list_instances()
        .await
        .ok()
        .and_then(|v| v.into_iter().next());

    let mut active_instance_id = None;
    let mut active_content = None;
    let mut active_saves = None;
    let mut active_snapshots = None;
    let mut active_components = None;
    let mut active_input_guard = None;

    if let Some(inst) = active_inst {
        let iid = inst.id.clone();
        let game_dir = resolve_game_dir(&state.paths, &inst);
        if game_dir.is_dir()
            && !state.processes.is_running(&iid)
            && needs_startup_content_sync(&state.db, &iid, &game_dir).await
        {
            let locks = state.instance_locks.clone();
            let id_sync = iid.clone();
            let st_sync = state.clone();
            let gd_sync = game_dir.clone();
            let _ = Box::pin(locks.scope_owner(Uuid::now_v7(), async move {
                let _g = st_sync
                    .instance_locks
                    .try_acquire(&id_sync, "后台静默同步选中实例目录")?;
                sync_instance_content(&st_sync.db, &st_sync.paths, &id_sync, &gd_sync, false).await
            }))
            .await;
        }

        let is_running = state.processes.is_running(&iid);
        active_content =
            list_instance_content_dtos(&state.db, &state.paths, &iid, None, is_running)
                .await
                .ok();
        if let Ok((saves, size_jobs)) =
            list_instance_saves_cached(&state.db, &iid, &game_dir.join("saves")).await
        {
            active_saves = Some(saves);
            if !size_jobs.is_empty() {
                let db_bg = state.db.clone();
                let iid_bg = iid.clone();
                let app_bg = app.clone();
                tokio::spawn(async move {
                    if compute_and_persist_world_save_sizes(&db_bg, &iid_bg, size_jobs).await {
                        let _ = app_bg.emit(INSTANCE_SAVES_UPDATED_EVENT, &iid_bg);
                    }
                });
            }
        }
        active_snapshots = list_instance_snapshots_dtos(&state.db, &iid).await.ok();
        if let Ok(comp_rows) = state.db.list_instance_components(&iid).await {
            active_components = Some(build_component_dtos(state, comp_rows).await);
        }
        active_input_guard = Some(get_input_guard_status(&state.db, Some(&iid)).await);
        active_instance_id = Some(iid);
    }

    wait_until_launcher_idle(state).await;
    let visual_media = list_instances_visual_media_inner(state)
        .await
        .unwrap_or_default();

    let bundle = Tier2PrewarmBundleDto {
        java_runtimes,
        system_memory,
        cas_stats,
        skin_avatars,
        visual_media,
        active_instance_id,
        active_content,
        active_saves,
        active_snapshots,
        active_components,
        active_input_guard,
    };
    state.prewarm.store_tier2_bundle(bundle.clone());
    let _ = app.emit(TIER2_PREWARM_READY_EVENT, &bundle);
}

async fn run_tier3_paced_remote_prewarm(app: &AppHandle, state: &Arc<AppState>) {
    let pace = async || {
        tokio::time::sleep(Duration::from_millis(250)).await;
        wait_until_launcher_idle(state).await;
    };

    pace().await;
    let latest_release = fetch_version_catalog(&state.net)
        .await
        .ok()
        .map(|c| c.latest.release)
        .unwrap_or_default();

    let instances = state.db.list_instances().await.unwrap_or_default();
    let active_inst = instances.first().cloned();
    let mut target_mcs = Vec::new();
    if let Some(ref inst) = active_inst {
        target_mcs.push(inst.mc_version.clone());
    }
    if !latest_release.is_empty() && !target_mcs.contains(&latest_release) {
        target_mcs.push(latest_release);
    }

    for mc in target_mcs {
        for loader in [
            LoaderKind::Fabric,
            LoaderKind::Forge,
            LoaderKind::NeoForge,
            LoaderKind::Quilt,
            LoaderKind::OptiFine,
        ] {
            pace().await;
            let _ = fetch_loader_versions(&state.net, &mc, loader).await;
        }
    }

    let active_id = active_inst.as_ref().map(|i| i.id.clone());
    for (platform, kind) in [
        (PlatformSource::Modrinth, ResourceKind::Mod),
        (PlatformSource::CurseForge, ResourceKind::Mod),
        (PlatformSource::Modrinth, ResourceKind::Modpack),
        (PlatformSource::CurseForge, ResourceKind::Modpack),
        (PlatformSource::Modrinth, ResourceKind::ResourcePack),
        (PlatformSource::CurseForge, ResourceKind::ResourcePack),
        (PlatformSource::Modrinth, ResourceKind::ShaderPack),
        (PlatformSource::CurseForge, ResourceKind::ShaderPack),
    ] {
        pace().await;
        warm_one_catalog_first_page(Some(app.clone()), state, platform, kind, active_id.clone())
            .await;
    }

    pace().await;
    let _ = state.p2p.get_runtime_status(&state.db).await;
    let _ = collect_bootstrap_nodes(&state.db, &state.net, false).await;

    pace().await;
    warm_launch_readiness(state, active_id.as_deref()).await;

    // One-time algorithm-version-gated `'none'` tombstone reset (never resets on every boot!)
    pace().await;
    let saved_algo = state
        .db
        .get_setting::<u32>("icon.backfill_algo_version")
        .await
        .ok()
        .flatten()
        .unwrap_or(0);
    if saved_algo < ICON_BACKFILL_ALGO_VERSION {
        let _ = state.db.reset_all_none_icon_tombstones().await;
        let _ = state
            .db
            .set_setting("icon.backfill_algo_version", &ICON_BACKFILL_ALGO_VERSION)
            .await;
    }

    for inst in instances {
        pace().await;
        if !state.processes.is_running(&inst.id) {
            let game_dir = resolve_game_dir(&state.paths, &inst);
            if game_dir.is_dir() && needs_startup_content_sync(&state.db, &inst.id, &game_dir).await
            {
                let locks = state.instance_locks.clone();
                let id_sync = inst.id.clone();
                let st_sync = state.clone();
                let _ = Box::pin(locks.scope_owner(Uuid::now_v7(), async move {
                    let _g = st_sync
                        .instance_locks
                        .try_acquire(&id_sync, "后台静默同步实例目录")?;
                    sync_instance_content(&st_sync.db, &st_sync.paths, &id_sync, &game_dir, false)
                        .await
                }))
                .await;
            }
        }
        if let Ok(rep) = run_instance_icon_backfill(state, &inst.id, false).await
            && rep.local_extracted + rep.remote_fetched > 0
        {
            let _ = app.emit(INSTANCE_ICONS_UPDATED_EVENT, &inst.id);
        }
    }
}
