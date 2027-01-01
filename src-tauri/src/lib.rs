#![allow(clippy::result_large_err)]

pub mod cli;
pub mod commands;
pub mod logging;
pub mod prewarm_coordinator;
pub mod prewarm_pipeline;
pub mod single_instance;
pub mod state;
pub mod task_bus;
pub mod visual_assets;

use std::sync::{Arc, Weak};

use core_auth::{AccountClaimRegistry, CredentialVault};
use core_db::Database;
use core_launcher::GameProcessManager;
use core_net::{MirrorPreference, NetClient};
use core_types::{
    AppSecrets, EnvironmentSafetyGuard, InstanceLockManager, ResolvedAppPaths, TaskRegistry,
};
#[cfg(any(debug_assertions, test))]
use specta_typescript::Typescript;
use tauri::Manager;
use tauri_specta::{Builder, collect_commands};
use tracing::info;

use crate::cli::{
    CliInvocation, dispatch_cli_invocation, is_main_window_visible, reveal_main_window,
};
use crate::logging::init_logging;
use crate::single_instance::{SingleInstanceOutcome, acquire_or_wake_existing};
use crate::state::AppState;

pub fn specta_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new().commands(collect_commands![
        // Zero-loading cold-boot snapshot & staggered smart prewarm coordinator
        prewarm_coordinator::get_boot_snapshot_cmd,
        prewarm_coordinator::peek_tier2_prewarm_bundle_cmd,
        prewarm_coordinator::notify_intro_completed_cmd,
        prewarm_coordinator::warm_station_intent_cmd,
        // System, preferences, mirror source, directories, external URL, input guard & CLI
        commands::system::get_system_diagnostics,
        commands::system::set_ui_preferences,
        commands::system::set_mirror_preference_cmd,
        commands::system::open_app_directory_cmd,
        commands::system::get_network_pool_health,
        commands::system::check_app_update,
        commands::system::open_external_url,
        commands::system::get_input_guard_status_cmd,
        commands::system::set_sticky_keys_hotkey_cmd,
        commands::system::get_cli_launch_command_preview_cmd,
        commands::system::take_pending_cli_action_cmd,
        // 20Hz TaskBus & task lifecycle
        commands::tasks::subscribe_task_bus,
        commands::tasks::unsubscribe_task_bus,
        commands::tasks::pause_task,
        commands::tasks::resume_task,
        commands::tasks::cancel_task,
        commands::tasks::dismiss_task,
        // Java discovery, portable provisioning & system memory
        commands::java::scan_local_javas,
        commands::java::provision_managed_java,
        commands::java::get_system_memory_info,
        // Accounts (Offline, Yggdrasil & Microsoft Device Code)
        commands::accounts::list_accounts,
        commands::accounts::create_offline_account_cmd,
        commands::accounts::set_default_account,
        commands::accounts::delete_account,
        commands::accounts::list_yggdrasil_servers,
        commands::accounts::discover_yggdrasil_server,
        commands::accounts::delete_yggdrasil_server,
        commands::accounts::login_yggdrasil,
        commands::accounts::select_yggdrasil_profile,
        commands::accounts::set_runtime_ms_client_id,
        commands::accounts::start_microsoft_login,
        commands::accounts::complete_microsoft_login,
        commands::accounts::cancel_microsoft_login,
        // Instances lifecycle, runtime/geek settings, folders, shortcuts & IME mod
        commands::instances::fetch_minecraft_versions,
        commands::instances::list_instances,
        commands::instances::create_vanilla_instance,
        commands::instances::install_vanilla_instance,
        commands::instances::delete_instance,
        commands::instances::update_instance_settings,
        commands::instances::update_instance_geek_settings_cmd,
        commands::instances::save_instance_all_settings_cmd,
        commands::instances::open_instance_folder,
        commands::instances::create_instance_desktop_shortcut_cmd,
        commands::instances::install_recommended_ime_mod_cmd,
        // Game process launch, termination & live log stream
        commands::launch::launch_instance,
        commands::launch::stop_instance,
        commands::launch::subscribe_game_logs,
        commands::launch::unsubscribe_game_logs,
        // Mod loader catalogs, modded instance creation & offline loader JAR installer
        commands::loaders::fetch_loader_versions,
        commands::loaders::create_modded_instance,
        commands::loaders::install_local_loader_jar,
        // Component stack & L3 custom patch / LWJGL switcher
        commands::components::get_instance_components,
        commands::components::get_component_default_patch_cmd,
        commands::components::attach_or_update_component,
        commands::components::remove_instance_component,
        commands::components::update_component_custom_patch,
        commands::components::switch_instance_lwjgl_version_cmd,
        // Global Read-Only CAS, instance content & Time Machine snapshots
        commands::storage::list_instance_content,
        commands::storage::list_instance_saves_cmd,
        commands::storage::sync_instance_content_cmd,
        commands::storage::inspect_dropped_paths,
        commands::storage::import_local_paths_to_instance_cmd,
        commands::storage::toggle_instance_content_item,
        commands::storage::delete_instance_content_item,
        commands::storage::decouple_instance_mod_to_copy,
        commands::storage::cancel_pending_mutation_cmd,
        commands::storage::list_instance_snapshots_cmd,
        commands::storage::create_instance_snapshot_cmd,
        commands::storage::rollback_instance_snapshot_cmd,
        commands::storage::delete_instance_snapshot_cmd,
        commands::storage::get_cas_storage_stats_cmd,
        commands::storage::run_cas_garbage_collection_cmd,
        commands::storage::backfill_instance_icons_cmd,
        // 4-in-1 Chinese Mod Platform, 5-format Modpacks & 3-way lossless updater
        commands::modplatform::peek_cached_modplatform_search_cmd,
        commands::modplatform::search_modplatform_cmd,
        commands::modplatform::get_platform_project_versions_cmd,
        commands::modplatform::inspect_project_for_instance_cmd,
        commands::modplatform::preview_resource_install_cmd,
        commands::modplatform::install_platform_resource_cmd,
        commands::modplatform::preview_batch_resource_install_cmd,
        commands::modplatform::install_batch_platform_resources_cmd,
        commands::modplatform::set_instance_file_lock_cmd,
        commands::modplatform::inspect_local_modpack_cmd,
        commands::modplatform::install_modpack_as_instance_cmd,
        commands::modplatform::check_instance_modpack_updates_cmd,
        commands::modplatform::preview_modpack_update_cmd,
        commands::modplatform::execute_modpack_update_cmd,
        commands::modplatform::get_blocked_downloads_state_cmd,
        commands::modplatform::submit_blocked_download_paths_cmd,
        commands::modplatform::cancel_blocked_downloads_cmd,
        commands::modplatform::set_runtime_curseforge_api_key_cmd,
        // Crash diagnosis, 1-click self-healing, 5-layer redaction & mclo.gs export
        commands::diagnostics::subscribe_crash_reports_cmd,
        commands::diagnostics::unsubscribe_crash_reports_cmd,
        commands::diagnostics::dismiss_instance_crash_cmd,
        commands::diagnostics::get_latest_crash_report_cmd,
        commands::diagnostics::diagnose_instance_logs_cmd,
        commands::diagnostics::execute_crash_fix_action_cmd,
        commands::diagnostics::list_instance_log_files_cmd,
        commands::diagnostics::read_instance_historical_log_cmd,
        commands::diagnostics::tail_instance_latest_log_cmd,
        commands::diagnostics::preview_redacted_log_cmd,
        commands::diagnostics::upload_redacted_log_mclogs_cmd,
        commands::diagnostics::export_diagnostic_bundle_cmd,
        // Zero-Admin EasyTier (no-tun) P2P Multiplayer & Room Environment Sync
        commands::multiplayer::get_p2p_runtime_status_cmd,
        commands::multiplayer::prepare_p2p_runtime_cmd,
        commands::multiplayer::import_local_p2p_runtime_cmd,
        commands::multiplayer::get_p2p_nodes_status_cmd,
        commands::multiplayer::get_p2p_settings_cmd,
        commands::multiplayer::set_p2p_custom_nodes_cmd,
        commands::multiplayer::create_p2p_host_room_cmd,
        commands::multiplayer::set_p2p_host_manual_port_cmd,
        commands::multiplayer::join_p2p_room_cmd,
        commands::multiplayer::leave_p2p_room_cmd,
        commands::multiplayer::get_p2p_room_state_cmd,
        commands::multiplayer::subscribe_p2p_room_state_cmd,
        commands::multiplayer::unsubscribe_p2p_room_state_cmd,
        commands::multiplayer::preview_p2p_environment_sync_cmd,
        commands::multiplayer::execute_p2p_environment_sync_cmd,
        commands::multiplayer::launch_instance_into_p2p_room_cmd,
        commands::multiplayer::sniff_clipboard_p2p_room_code_cmd,
        // Native Minecraft block textures, instance screenshots/world icons & 3D skin avatars
        commands::visuals::get_visual_bootstrap_status_cmd,
        commands::visuals::run_visual_bootstrap_cmd,
        commands::visuals::get_mc_native_textures_cmd,
        commands::visuals::list_instances_visual_media_cmd,
        commands::visuals::get_account_skin_avatar_cmd,
        commands::visuals::list_account_skin_avatars_cmd,
        commands::visuals::set_account_local_skin_cmd,
        commands::visuals::update_account_local_skin_cmd,
        commands::visuals::refresh_account_skin_cmd,
        commands::visuals::preview_yggdrasil_profile_skin_cmd,
    ])
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = specta_builder();

    #[cfg(debug_assertions)]
    builder
        .export(Typescript::default(), "../src/bindings.ts")
        .expect("Failed to export TypeScript bindings via tauri-specta");

    let paths = ResolvedAppPaths::resolve_current().expect("Failed to resolve MorphCraft paths");
    core_installer::set_installer_catalog_cache_dir(
        paths.store_dir.join("caches").join("manifests"),
    );
    let safety_report = EnvironmentSafetyGuard::inspect(&paths.exe_dir, &paths.canonical_data_dir);

    let cli_args: Vec<String> = std::env::args().skip(1).collect();
    let startup_cli = CliInvocation::parse(&cli_args);
    let is_headless_primary = startup_cli.is_headless_launch();

    let app_handle_slot: Arc<parking_lot::Mutex<Option<tauri::AppHandle>>> =
        Arc::new(parking_lot::Mutex::new(None));
    // Store `Weak<AppState>` so the detached `"morphcraft-single-instance"` loopback thread
    // NEVER pins `Arc<AppState>` alive past `RunEvent::Exit`, allowing `WorkerGuard` log flush
    // and `SingleInstanceGuard` cleanup on exit!
    let state_slot: Arc<parking_lot::Mutex<Option<Weak<AppState>>>> =
        Arc::new(parking_lot::Mutex::new(None));
    let pending_early_wakes: Arc<parking_lot::Mutex<Vec<Vec<String>>>> =
        Arc::new(parking_lot::Mutex::new(Vec::new()));
    let app_handle_for_wake = app_handle_slot.clone();
    let state_for_wake = state_slot.clone();
    let pending_wakes_for_cb = pending_early_wakes.clone();

    let single_instance_guard =
        match acquire_or_wake_existing(&paths.canonical_data_dir, cli_args, move |incoming_args| {
            info!(?incoming_args, "Received single-instance wake-up request");
            let handle_opt = app_handle_for_wake.lock().clone();
            let st_opt = state_for_wake.lock().as_ref().and_then(Weak::upgrade);
            if let (Some(handle), Some(st)) = (handle_opt, st_opt) {
                let parsed = CliInvocation::parse(&incoming_args);
                if parsed.launch.is_some() || parsed.show.is_some() || parsed.import_path.is_some()
                {
                    let headless = !is_main_window_visible(&handle) && parsed.is_headless_launch();
                    dispatch_cli_invocation(handle, st, parsed, headless);
                } else {
                    reveal_main_window(&handle);
                }
            } else {
                pending_wakes_for_cb.lock().push(incoming_args);
            }
        })
        .expect("Failed to initialize single-instance data_dir lock")
        {
            SingleInstanceOutcome::Primary(guard) => guard,
            SingleInstanceOutcome::ForwardedToExisting => {
                return;
            }
        };

    let log_guard = init_logging(&paths.logs_dir);
    info!(
        mode = ?paths.mode,
        data_dir = %paths.canonical_data_dir.display(),
        lock_fingerprint = %single_instance_guard.lock_fingerprint,
        safety_ok = safety_report.safe_to_proceed,
        headless = is_headless_primary,
        "MorphCraft kernel initialized"
    );

    let db = tauri::async_runtime::block_on(Database::connect_and_migrate(
        &paths.db_file,
        &paths.backups_dir,
    ))
    .expect("Failed to initialize SQLite database");

    let saved_mirror_pref =
        tauri::async_runtime::block_on(db.get_setting::<MirrorPreference>("net.mirror_preference"))
            .ok()
            .flatten()
            .unwrap_or(MirrorPreference::SmartDomestic);

    let net = NetClient::new(&paths.bootstrap_config.network_proxy, saved_mirror_pref, 24)
        .expect("Failed to initialize NetClient");

    let vault = CredentialVault::new(paths.mode, paths.canonical_data_dir.clone());
    let mut secrets = AppSecrets::new();
    if let Ok(Some(saved_cid)) = vault.get_secret("secret_override:ms_client_id") {
        secrets.set_runtime_ms_client_id(Some(saved_cid.to_string()));
    }
    if let Ok(Some(saved_cf)) = vault.get_secret("secret_override:curseforge_api_key") {
        secrets.set_runtime_curseforge_api_key(Some(saved_cf.to_string()));
    }

    let instance_locks = InstanceLockManager::new();
    let processes = GameProcessManager::with_locks(instance_locks.clone());
    tauri::async_runtime::block_on(processes.reconcile_persisted_processes(db.clone(), &paths));

    let ipc_file_for_exit = single_instance_guard.ipc_file_path().to_path_buf();
    let app_state = AppState::new(
        paths,
        safety_report,
        db,
        net,
        vault,
        AccountClaimRegistry::new(),
        processes,
        TaskRegistry::new(),
        instance_locks,
        secrets,
        single_instance_guard,
        log_guard,
    );
    *state_slot.lock() = Some(Arc::downgrade(&app_state));
    let state_slot_for_exit = state_slot.clone();
    let app_handle_slot_for_exit = app_handle_slot.clone();
    let app_state_for_setup = app_state.clone();
    let app_state_for_media = app_state.clone();
    let p2p_for_exit = app_state.p2p.clone();

    let mut updater_builder = tauri_plugin_updater::Builder::new();
    if let Some(pubkey) = option_env!("MORPHCRAFT_UPDATER_PUBKEY")
        && !pubkey.is_empty()
    {
        updater_builder = updater_builder.pubkey(pubkey);
    }

    tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol("mcmedia", move |_ctx, request, responder| {
            if let Some(ram_hit) = visual_assets::media_protocol::try_handle_mcmedia_ram_hit(
                &app_state_for_media,
                &request,
            ) {
                responder.respond(ram_hit);
                return;
            }
            let st = app_state_for_media.clone();
            tauri::async_runtime::spawn(async move {
                let resp = tokio::task::spawn_blocking(move || {
                    visual_assets::media_protocol::handle_mcmedia_request(&st, request)
                })
                .await
                .unwrap_or_else(|_| visual_assets::media_protocol::internal_error_media_response());
                responder.respond(resp);
            });
        })
        .plugin(updater_builder.build())
        .manage(app_state)
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            let handle = app.handle().clone();
            *app_handle_slot.lock() = Some(handle.clone());
            builder.mount_events(app)?;

            if !is_headless_primary {
                reveal_main_window(&handle);
            }
            prewarm_coordinator::spawn_background_runtime_bridges(
                handle.clone(),
                app_state_for_setup.clone(),
                is_headless_primary,
            );

            if startup_cli.launch.is_some()
                || startup_cli.show.is_some()
                || startup_cli.import_path.is_some()
            {
                dispatch_cli_invocation(
                    handle.clone(),
                    app_state_for_setup.clone(),
                    startup_cli,
                    is_headless_primary,
                );
            }

            let queued: Vec<Vec<String>> = std::mem::take(&mut *pending_early_wakes.lock());
            for incoming in queued {
                let parsed = CliInvocation::parse(&incoming);
                if parsed.launch.is_some() || parsed.show.is_some() || parsed.import_path.is_some()
                {
                    let headless = !is_main_window_visible(&handle) && parsed.is_headless_launch();
                    dispatch_cli_invocation(
                        handle.clone(),
                        app_state_for_setup.clone(),
                        parsed,
                        headless,
                    );
                } else {
                    reveal_main_window(&handle);
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building MorphCraft application")
        .run(move |app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                p2p_for_exit.shutdown_blocking();
                if let Some(st) = app_handle.try_state::<Arc<AppState>>() {
                    drop(st.log_guard.lock().take());
                } else if let Some(st) = state_slot_for_exit.lock().as_ref().and_then(Weak::upgrade)
                {
                    drop(st.log_guard.lock().take());
                }
                *state_slot_for_exit.lock() = None;
                *app_handle_slot_for_exit.lock() = None;
                let _ = std::fs::remove_file(&ipc_file_for_exit);
            }
        });
}

#[cfg(test)]
mod architecture_guard_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies that all exposed IPC commands and DTOs obey the 53-bit `SafeJsUint` contract
    /// under Specta's strict default `BigIntExportBehavior::Fail` and refreshes `../src/bindings.ts`.
    #[test]
    fn export_typescript_bindings_strict_no_bigint() {
        let out_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/bindings.ts");
        specta_builder()
            .export(Typescript::default(), &out_path)
            .expect("tauri-specta export must succeed without forbidden raw 64-bit integers");

        let content = std::fs::read_to_string(&out_path).expect("read bindings.ts");
        assert!(
            content.contains("export type SafeJsUint = number;"),
            "SafeJsUint must export cleanly as non-null TS `number`"
        );
        assert!(
            !content.contains(": bigint") && !content.contains("= bigint"),
            "bindings.ts must not contain JS `bigint` types that mismatch JSON.parse runtime numbers"
        );
        assert!(content.contains("subscribeTaskBus"));
        assert!(content.contains("unsubscribeTaskBus"));
        assert!(content.contains("launchInstance"));
        assert!(content.contains("fetchMinecraftVersions"));
        assert!(content.contains("subscribeGameLogs"));
        assert!(content.contains("unsubscribeGameLogs"));
        assert!(content.contains("fetchLoaderVersions"));
        assert!(content.contains("createModdedInstance"));
        assert!(content.contains("getInstanceComponents"));
        assert!(content.contains("installLocalLoaderJar"));
        assert!(content.contains("cancelMicrosoftLogin"));
        assert!(content.contains("openInstanceFolder"));
        assert!(content.contains("listInstanceContent"));
        assert!(content.contains("importLocalPathsToInstanceCmd"));
        assert!(content.contains("rollbackInstanceSnapshotCmd"));
        assert!(content.contains("getCasStorageStatsCmd"));
        assert!(content.contains("runCasGarbageCollectionCmd"));
        assert!(content.contains("cancelPendingMutationCmd"));
        assert!(content.contains("peekCachedModplatformSearchCmd"));
        assert!(content.contains("searchModplatformCmd"));
        assert!(content.contains("previewResourceInstallCmd"));
        assert!(content.contains("installPlatformResourceCmd"));
        assert!(content.contains("inspectLocalModpackCmd"));
        assert!(content.contains("installModpackAsInstanceCmd"));
        assert!(content.contains("previewModpackUpdateCmd"));
        assert!(content.contains("executeModpackUpdateCmd"));
        assert!(content.contains("getBlockedDownloadsStateCmd"));
        assert!(content.contains("setRuntimeCurseforgeApiKeyCmd"));
        assert!(content.contains("subscribeCrashReportsCmd"));
        assert!(content.contains("unsubscribeCrashReportsCmd"));
        assert!(content.contains("diagnoseInstanceLogsCmd"));
        assert!(content.contains("executeCrashFixActionCmd"));
        assert!(content.contains("previewRedactedLogCmd"));
        assert!(content.contains("uploadRedactedLogMclogsCmd"));
        assert!(content.contains("exportDiagnosticBundleCmd"));
        assert!(content.contains("updateInstanceGeekSettingsCmd"));
        assert!(content.contains("switchInstanceLwjglVersionCmd"));
        assert!(content.contains("createInstanceDesktopShortcutCmd"));
        assert!(content.contains("getInputGuardStatusCmd"));
        assert!(content.contains("installRecommendedImeModCmd"));
        assert!(content.contains("setMirrorPreferenceCmd"));
        assert!(content.contains("openAppDirectoryCmd"));
        assert!(content.contains("getP2pRuntimeStatusCmd"));
        assert!(content.contains("createP2pHostRoomCmd"));
        assert!(content.contains("joinP2pRoomCmd"));
        assert!(content.contains("subscribeP2pRoomStateCmd"));
        assert!(content.contains("unsubscribeP2pRoomStateCmd"));
        assert!(content.contains("previewP2pEnvironmentSyncCmd"));
        assert!(content.contains("executeP2pEnvironmentSyncCmd"));
        assert!(content.contains("launchInstanceIntoP2pRoomCmd"));
        assert!(content.contains("getMcNativeTexturesCmd"));
        assert!(content.contains("listInstancesVisualMediaCmd"));
        assert!(content.contains("getAccountSkinAvatarCmd"));
    }
}
