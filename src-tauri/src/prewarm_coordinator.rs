use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use core_installer::{LoaderKind, fetch_loader_versions, fetch_version_catalog};
use core_java::{JavaArch, JavaRuntimeInfo, SystemMemoryRecommendation, probe_system_memory};
use core_launcher::{InputGuardStatusDto, get_input_guard_status, resolve_game_dir};
use core_modplatform::{PlatformSource, ResourceKind};
use core_p2p::collect_bootstrap_nodes;
use core_storage::{
    CasStorageStatsDto, InstanceContentListDto, InstanceSnapshotDto, WorldSaveSummaryDto,
    list_instance_saves_cached, peek_clean_synced_dir_report, sync_instance_content,
};
use core_types::{AppError, UiErrorPayload};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, State};
use tokio::sync::Notify;

use crate::commands::accounts::{AccountDto, YggdrasilServerDto};
use crate::commands::components::InstanceComponentDto;
use crate::commands::instances::{InstanceDto, instance_row_to_dto};
use crate::commands::system::{SystemDiagnosticsDto, get_system_diagnostics_inner};
use crate::prewarm_pipeline::{warm_launch_readiness, warm_one_catalog_first_page};
use crate::state::AppState;
use crate::visual_assets::bootstrap::{VisualBootstrapStatusDto, check_visual_bootstrap_status};
use crate::visual_assets::skin_avatar::resolve_skin_cached;
use crate::visual_assets::{
    AccountSkinAvatarDto, InstanceVisualMediaDto, McNativeTexturePackDto,
    load_or_extract_mc_textures,
};

pub use crate::prewarm_pipeline::spawn_background_runtime_bridges;

pub const TIER2_PREWARM_READY_EVENT: &str = "morphcraft://tier2-prewarm-ready";
pub const INSTANCES_CHANGED_EVENT: &str = "morphcraft://instances-changed";
pub const BLOCKED_SESSION_UPDATED_EVENT: &str = "morphcraft://blocked-session-updated";

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BootSnapshotDto {
    pub diagnostics: SystemDiagnosticsDto,
    pub instances: Vec<InstanceDto>,
    pub accounts: Vec<AccountDto>,
    pub yggdrasil_servers: Vec<YggdrasilServerDto>,
    pub input_guard_global: InputGuardStatusDto,
    pub visual_bootstrap: VisualBootstrapStatusDto,
    pub active_instance_id: Option<String>,
    pub active_textures: McNativeTexturePackDto,
    pub active_skin_avatar: AccountSkinAvatarDto,
    pub system_memory: SystemMemoryRecommendation,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Tier2PrewarmBundleDto {
    pub java_runtimes: Vec<JavaRuntimeInfo>,
    pub system_memory: SystemMemoryRecommendation,
    pub cas_stats: Option<CasStorageStatsDto>,
    pub skin_avatars: Vec<AccountSkinAvatarDto>,
    pub visual_media: Vec<InstanceVisualMediaDto>,
    pub active_instance_id: Option<String>,
    pub active_content: Option<InstanceContentListDto>,
    pub active_saves: Option<Vec<WorldSaveSummaryDto>>,
    pub active_snapshots: Option<Vec<InstanceSnapshotDto>>,
    pub active_components: Option<Vec<InstanceComponentDto>>,
    pub active_input_guard: Option<InputGuardStatusDto>,
}

pub struct PrewarmCoordinatorState {
    intro_completed: AtomicBool,
    intro_notify: Notify,
    latest_tier2: Mutex<Option<Tier2PrewarmBundleDto>>,
    station_cooldowns: Mutex<HashMap<String, Instant>>,
}

impl Default for PrewarmCoordinatorState {
    fn default() -> Self {
        Self::new()
    }
}

impl PrewarmCoordinatorState {
    pub fn new() -> Self {
        Self {
            intro_completed: AtomicBool::new(false),
            intro_notify: Notify::new(),
            latest_tier2: Mutex::new(None),
            station_cooldowns: Mutex::new(HashMap::new()),
        }
    }

    pub fn mark_intro_completed(&self) {
        if !self.intro_completed.swap(true, Ordering::Release) {
            self.intro_notify.notify_waiters();
        }
    }

    pub(crate) async fn wait_for_intro_or_timeout(&self, max_wait: Duration) {
        if self.intro_completed.load(Ordering::Acquire) {
            return;
        }
        let notified = self.intro_notify.notified();
        if self.intro_completed.load(Ordering::Acquire) {
            return;
        }
        let _ = tokio::time::timeout(max_wait, notified).await;
    }

    pub(crate) fn store_tier2_bundle(&self, bundle: Tier2PrewarmBundleDto) {
        *self.latest_tier2.lock() = Some(bundle);
    }

    fn should_fire_station_intent(&self, key: &str, cooldown: Duration) -> bool {
        let now = Instant::now();
        let mut guard = self.station_cooldowns.lock();
        if guard
            .get(key)
            .is_some_and(|&prev| now.saturating_duration_since(prev) < cooldown)
        {
            return false;
        }
        if guard.len() >= 32 {
            guard.clear();
        }
        guard.insert(key.to_string(), now);
        true
    }
}

#[tauri::command]
pub async fn get_boot_snapshot_cmd(
    state: State<'_, Arc<AppState>>,
) -> Result<BootSnapshotDto, UiErrorPayload> {
    let st = state.inner().clone();
    let paths_for_boot = st.paths.clone();

    let (
        diag_res,
        inst_rows_res,
        acc_rows_res,
        ygg_rows_res,
        input_guard_global,
        boot_blocking_res,
    ) = tokio::join!(
        get_system_diagnostics_inner(&st),
        st.db.list_instances(),
        st.db.list_accounts(),
        st.db.list_yggdrasil_servers(),
        get_input_guard_status(&st.db, None),
        tokio::task::spawn_blocking(move || {
            let vb = check_visual_bootstrap_status(&paths_for_boot);
            let mem = probe_system_memory(JavaArch::host_arch());
            (vb, mem)
        }),
    );

    let diagnostics = diag_res?;
    let inst_rows = inst_rows_res.map_err(UiErrorPayload::from)?;
    let acc_rows = acc_rows_res.map_err(UiErrorPayload::from)?;
    let ygg_rows = ygg_rows_res.map_err(UiErrorPayload::from)?;
    let (visual_bootstrap, system_memory) = boot_blocking_res.map_err(|e| {
        UiErrorPayload::from(AppError::Internal(format!("冷启动探针线程异常: {e}")))
    })?;

    let running = st.processes.list_running();
    let active_inst_row = inst_rows.first().cloned();
    let active_instance_id = active_inst_row.as_ref().map(|r| r.id.clone());

    let selected_acc = acc_rows
        .iter()
        .find(|a| a.is_default)
        .or_else(|| acc_rows.first());

    let inst_game_dir = active_inst_row.as_ref().map(|inst| {
        let dir = resolve_game_dir(&st.paths, inst);
        st.visuals.register_instance_game_dir(&inst.id, dir.clone());
        (dir, inst.mc_version.clone())
    });

    let st_tex = st.clone();
    let (tex_res, active_skin_avatar) = tokio::join!(
        tokio::task::spawn_blocking(move || {
            let (dir_opt, mc_opt) = match inst_game_dir {
                Some((ref d, ref m)) => (Some(d.as_path()), Some(m.as_str())),
                None => (None, None),
            };
            (*load_or_extract_mc_textures(&st_tex.paths, dir_opt, mc_opt, &st_tex.visuals)).clone()
        }),
        resolve_skin_cached(selected_acc, &st.paths, &st.net, &st.visuals),
    );
    let active_textures = tex_res.map_err(|e| {
        UiErrorPayload::from(AppError::Internal(format!("加载首屏方块贴图异常: {e}")))
    })?;

    let instances: Vec<InstanceDto> = inst_rows
        .into_iter()
        .map(|r| instance_row_to_dto(r, &running))
        .collect();
    let accounts: Vec<AccountDto> = acc_rows.into_iter().map(AccountDto::from).collect();
    let yggdrasil_servers: Vec<YggdrasilServerDto> =
        ygg_rows.into_iter().map(YggdrasilServerDto::from).collect();

    Ok(BootSnapshotDto {
        diagnostics,
        instances,
        accounts,
        yggdrasil_servers,
        input_guard_global,
        visual_bootstrap,
        active_instance_id,
        active_textures,
        active_skin_avatar,
        system_memory,
    })
}

#[tauri::command]
pub async fn peek_tier2_prewarm_bundle_cmd(
    state: State<'_, Arc<AppState>>,
) -> Result<Option<Tier2PrewarmBundleDto>, UiErrorPayload> {
    Ok(state.prewarm.latest_tier2.lock().clone())
}

#[tauri::command]
pub async fn notify_intro_completed_cmd(
    state: State<'_, Arc<AppState>>,
) -> Result<(), UiErrorPayload> {
    state.prewarm.mark_intro_completed();
    Ok(())
}

#[tauri::command]
pub async fn warm_station_intent_cmd(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    station: String,
    instance_id: Option<String>,
) -> Result<(), UiErrorPayload> {
    if state.processes.running_count() > 0 || state.tasks.has_active_tasks() {
        return Ok(());
    }
    let key = format!(
        "{}:{}",
        station.trim(),
        instance_id.as_deref().unwrap_or("-")
    );
    if !state
        .prewarm
        .should_fire_station_intent(&key, Duration::from_secs(30))
    {
        return Ok(());
    }

    let st = state.inner().clone();
    tokio::spawn(async move {
        match station.trim() {
            "portal" | "multiplayer" => {
                let _ = tokio::join!(
                    st.p2p.get_runtime_status(&st.db),
                    collect_bootstrap_nodes(&st.db, &st.net, true),
                );
            }
            "crafting" | "new_version" => {
                if let Ok(cat) = fetch_version_catalog(&st.net).await
                    && !cat.latest.release.is_empty()
                {
                    for kind in [
                        LoaderKind::Fabric,
                        LoaderKind::Forge,
                        LoaderKind::NeoForge,
                        LoaderKind::Quilt,
                        LoaderKind::OptiFine,
                    ] {
                        let _ = fetch_loader_versions(&st.net, &cat.latest.release, kind).await;
                    }
                }
            }
            "enchanting" | "download" => {
                for platform in [PlatformSource::Modrinth, PlatformSource::CurseForge] {
                    warm_one_catalog_first_page(
                        Some(app.clone()),
                        &st,
                        platform,
                        ResourceKind::Mod,
                        instance_id.clone(),
                    )
                    .await;
                }
            }
            "chest" | "mods" => {
                if let Some(ref iid) = instance_id
                    && let Ok(Some(inst)) = st.db.get_instance(iid).await
                {
                    let gdir = resolve_game_dir(&st.paths, &inst);
                    let iid_c = iid.clone();
                    let gdir_c = gdir.clone();
                    let clean = tokio::task::spawn_blocking(move || {
                        peek_clean_synced_dir_report(&iid_c, &gdir_c).is_some()
                    })
                    .await
                    .unwrap_or(false);
                    if !clean && !st.processes.is_running(iid) {
                        let _ = sync_instance_content(&st.db, &st.paths, iid, &gdir, false).await;
                    }
                    let _ = list_instance_saves_cached(&st.db, iid, &gdir.join("saves")).await;
                }
            }
            "launch" => {
                warm_launch_readiness(&st, instance_id.as_deref()).await;
            }
            _ => {}
        }
    });
    Ok(())
}
