// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors

mod env_repair;
mod mod_fixes;
mod runtime_fixes;
mod sandbox;
mod world_and_config;

pub use env_repair::arg_references_dir_on_component_boundary;
pub use sandbox::validate_single_mod_rel_path;
pub use world_and_config::{
    is_zero_or_null_corrupted_file, reset_corrupted_configs_safely,
    restore_world_level_dat_from_old,
};

use core_auth::{AccountClaimRegistry, CredentialVault};
use core_db::Database;
use core_modplatform::BlockedDownloadRegistry;
use core_net::NetClient;
use core_types::{AppError, AppResult, InstanceLockManager, ResolvedAppPaths, TaskRegistry};
use uuid::Uuid;

use crate::crash_analyzer::types::{FixAction, FixExecutionResultDto};
use crate::process_tracker::resolve_game_dir;

/// Executes any of the 16 strongly typed `FixAction` variants transactionally under
/// `InstanceLockManager` (with automatic Time Machine snapshot / `.corrupted.bak` protection).
#[allow(clippy::too_many_arguments)]
pub async fn execute_fix_action(
    db: &Database,
    net: &NetClient,
    paths: &ResolvedAppPaths,
    tasks: &TaskRegistry,
    locks: &InstanceLockManager,
    blocked_downloads: &BlockedDownloadRegistry,
    vault: &CredentialVault,
    claims: &AccountClaimRegistry,
    ms_client_id: Option<&str>,
    curseforge_api_key: Option<String>,
    instance_id: &str,
    action: FixAction,
) -> AppResult<FixExecutionResultDto> {
    execute_fix_action_with_context(
        db,
        net,
        paths,
        tasks,
        locks,
        blocked_downloads,
        vault,
        claims,
        ms_client_id,
        curseforge_api_key,
        instance_id,
        None,
        action,
    )
    .await
}

/// Context-aware variant of `execute_fix_action` that also knows the account ID used by the most
/// recent launch (so `H1_EXPIRED_SESSION_TOKEN_401` force-refreshes the exact session account).
#[allow(clippy::too_many_arguments)]
pub async fn execute_fix_action_with_context(
    db: &Database,
    net: &NetClient,
    paths: &ResolvedAppPaths,
    tasks: &TaskRegistry,
    locks: &InstanceLockManager,
    blocked_downloads: &BlockedDownloadRegistry,
    vault: &CredentialVault,
    claims: &AccountClaimRegistry,
    ms_client_id: Option<&str>,
    curseforge_api_key: Option<String>,
    instance_id: &str,
    last_launch_account_id: Option<&str>,
    action: FixAction,
) -> AppResult<FixExecutionResultDto> {
    let owner = Uuid::now_v7();
    let iid = instance_id.to_string();

    Box::pin(locks.scope_owner(owner, async {
        let _lock = locks.try_acquire(&iid, "执行崩溃修复")?;
        let inst = db
            .get_instance(&iid)
            .await?
            .ok_or_else(|| AppError::Validation(format!("找不到实例: {iid}")))?;
        let game_dir = resolve_game_dir(paths, &inst);
        let instance_root = paths.instances_dir.join(&inst.id);

        match action {
            FixAction::SwitchManagedJava {
                target_major,
                require_64bit,
                auto_relaunch,
                ..
            } => {
                runtime_fixes::exec_switch_managed_java(
                    db,
                    net,
                    paths,
                    tasks,
                    &inst,
                    target_major,
                    require_64bit,
                    auto_relaunch,
                )
                .await
            }
            FixAction::SanitizeInvalidJvmArgs {
                offending_flags,
                auto_relaunch,
            } => {
                runtime_fixes::exec_sanitize_invalid_jvm_args(
                    db,
                    &inst,
                    &offending_flags,
                    auto_relaunch,
                )
                .await
            }
            FixAction::UpgradeLoaderVersion {
                loader_uid,
                recommended_min_version,
                auto_relaunch,
            } => {
                runtime_fixes::exec_upgrade_loader_version(
                    db,
                    net,
                    paths,
                    tasks,
                    &inst,
                    &game_dir,
                    &loader_uid,
                    recommended_min_version.as_deref(),
                    auto_relaunch,
                )
                .await
            }
            FixAction::IncreaseJvmHeapMemory {
                previous_mb,
                recommended_mb,
                auto_relaunch,
            } => {
                runtime_fixes::exec_increase_jvm_heap_memory(
                    db,
                    &inst,
                    previous_mb,
                    recommended_mb,
                    auto_relaunch,
                )
                .await
            }
            FixAction::ResolveNativePageFileExhaustion {
                safe_lower_xmx_mb,
                open_windows_pagefile_dialog,
            } => {
                runtime_fixes::exec_resolve_native_pagefile_exhaustion(
                    db,
                    &inst,
                    safe_lower_xmx_mb,
                    open_windows_pagefile_dialog,
                )
                .await
            }
            FixAction::BindHighPerformanceGpu {
                javaw_abs_path,
                also_soft_disable_shader,
                auto_relaunch,
            } => {
                runtime_fixes::exec_bind_high_performance_gpu(
                    db,
                    paths,
                    &inst,
                    &game_dir,
                    &javaw_abs_path,
                    also_soft_disable_shader,
                    auto_relaunch,
                )
                .await
            }
            FixAction::InstallMissingDependencies {
                requirements,
                auto_relaunch,
            } => {
                mod_fixes::exec_install_missing_dependencies(
                    db,
                    paths,
                    net,
                    tasks,
                    locks,
                    blocked_downloads,
                    curseforge_api_key,
                    &inst,
                    &game_dir,
                    &requirements,
                    auto_relaunch,
                )
                .await
            }
            FixAction::DisableSuspectMods {
                targets,
                create_snapshot_first,
                auto_relaunch,
            } => {
                mod_fixes::exec_disable_suspect_mods(
                    db,
                    paths,
                    &inst,
                    &game_dir,
                    &targets,
                    create_snapshot_first,
                    auto_relaunch,
                )
                .await
            }
            FixAction::ReplaceOptiFineWithModernShaderStack {
                optifine_paths_to_disable,
                install_mods,
                auto_relaunch,
            } => {
                mod_fixes::exec_replace_optifine_with_modern_shader_stack(
                    db,
                    paths,
                    net,
                    tasks,
                    locks,
                    blocked_downloads,
                    curseforge_api_key,
                    &inst,
                    &game_dir,
                    &optifine_paths_to_disable,
                    &install_mods,
                    auto_relaunch,
                )
                .await
            }
            FixAction::NormalizeNonAsciiModFilenames {
                rename_pairs,
                auto_relaunch,
            } => {
                mod_fixes::exec_normalize_non_ascii_mod_filenames(
                    db,
                    paths,
                    &inst,
                    &game_dir,
                    &rename_pairs,
                    auto_relaunch,
                )
                .await
            }
            FixAction::CleanExtractedModDirectories {
                offending_rel_dirs,
                auto_relaunch,
            } => mod_fixes::exec_clean_extracted_mod_directories(
                &instance_root,
                &game_dir,
                &offending_rel_dirs,
                auto_relaunch,
            ),
            FixAction::RollbackToLastSnapshot {
                snapshot_id,
                snapshot_reason,
                auto_relaunch,
            } => {
                mod_fixes::exec_rollback_to_last_snapshot(
                    db,
                    paths,
                    &inst,
                    &game_dir,
                    &snapshot_id,
                    &snapshot_reason,
                    auto_relaunch,
                )
                .await
            }
            FixAction::SoftResetRenderPacks {
                disable_shaderpack,
                clear_resourcepacks,
                auto_relaunch,
            } => Ok(world_and_config::exec_soft_reset_render_packs(
                &game_dir,
                disable_shaderpack,
                clear_resourcepacks,
                auto_relaunch,
            )),
            FixAction::ResetCorruptedConfigFiles {
                relative_paths,
                scan_null_byte_tomls,
                backup_old,
                auto_relaunch,
            } => world_and_config::exec_reset_corrupted_config_files(
                &game_dir,
                &relative_paths,
                scan_null_byte_tomls,
                backup_old,
                auto_relaunch,
            ),
            FixAction::RestoreWorldLevelDatFromOld { world_folder_name } => {
                world_and_config::exec_restore_world_level_dat_from_old(
                    &game_dir,
                    &world_folder_name,
                )
            }
            FixAction::SystemEnvironmentRepair {
                verify_and_repair_libraries,
                re_extract_ascii_natives,
                kill_zombie_pids,
                silent_refresh_account_id,
                open_system_clock_sync,
                open_external_guide_url,
                auto_relaunch,
            } => {
                env_repair::exec_system_environment_repair(
                    db,
                    net,
                    paths,
                    tasks,
                    vault,
                    claims,
                    ms_client_id,
                    &inst,
                    &instance_root,
                    &game_dir,
                    last_launch_account_id,
                    verify_and_repair_libraries,
                    re_extract_ascii_natives,
                    &kill_zombie_pids,
                    silent_refresh_account_id.as_deref(),
                    open_system_clock_sync,
                    open_external_guide_url.as_deref(),
                    auto_relaunch,
                )
                .await
            }
        }
    }))
    .await
}
