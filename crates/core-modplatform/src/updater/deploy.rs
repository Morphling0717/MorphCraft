use std::collections::HashSet;
use std::fs;
use std::sync::Arc;

use core_db::{Database, InstallJobRow};
use core_installer::{
    ModdedInstanceSpec, create_modded_instance_record_with_id, ensure_vanilla_files_ready,
};
use core_net::NetClient;
use core_storage::{
    apply_add_blob_with_state_now, remove_dir_all_preserving_cas_readonly, sync_instance_content,
};
use core_types::{
    AppError, AppResult, InstanceLockManager, ResolvedAppPaths, TaskNode, unix_timestamp_ms,
};
use uuid::Uuid;

use super::common::{TempDirDrop, build_instance_modpack_meta, instance_game_dir};
use super::override_merge::extract_fresh_overrides_and_record_baselines;
use super::source_resolver::resolve_modpack_source_to_archive;
use super::target_materializer::materialize_modpack_targets;
use crate::blocked_watcher::{
    BlockedDownloadRegistry, BlockedFileSpec, make_instance_capture_callback,
};
use crate::installer::ActiveInstallJobGuard;
use crate::models::{InstallModpackReq, InstallModpackResultDto};
use crate::modpack::{ModpackOverrideEntry, parse_modpack_archive};

/// Deploys a local or online modpack (any of the 5 formats) into a brand-new isolated instance,
/// holding `instance_locks` before the DB row is created, cleanly rolling back the partial
/// instance on content materialization failure/cancel, routing CAS files into the global pool
/// (`origin = "modpack"`), routing non-CAS remote files & overrides as writable files with
/// `instance_override_baselines`, and marking `"pending_runtime"` when `auto_prepare_runtime == false`.
#[allow(clippy::too_many_arguments)]
pub async fn install_modpack_as_instance(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    blocked_registry: &BlockedDownloadRegistry,
    instance_locks: &InstanceLockManager,
    is_running_fn: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    curseforge_api_key: Option<String>,
    req: &InstallModpackReq,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<InstallModpackResultDto> {
    let handle = resolve_modpack_source_to_archive(
        paths,
        net,
        curseforge_api_key.clone(),
        &req.source,
        task_node.map(|n| n.as_ref()),
    )
    .await?;

    let archive_for_parse = handle.path.clone();
    let spec = tokio::task::spawn_blocking(move || parse_modpack_archive(&archive_for_parse))
        .await
        .map_err(|e| AppError::Internal(format!("解析整合包线程异常: {e}")))??;

    let chosen_name = req
        .instance_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| spec.name.clone());

    let new_instance_id = Uuid::now_v7().to_string();
    let _instance_lock = instance_locks.try_acquire(&new_instance_id, "部署整合包")?;

    let inst = create_modded_instance_record_with_id(
        db,
        paths,
        &ModdedInstanceSpec {
            name: chosen_name.clone(),
            mc_version: spec.mc_version.clone(),
            primary_loader: spec.primary_loader,
            primary_version: spec.primary_loader_version.clone(),
            optifine_version: spec.optifine_version.clone(),
            liteloader_version: spec.liteloader_version.clone(),
        },
        Some(new_instance_id),
    )
    .await?;

    let game_dir = instance_game_dir(&inst, paths);
    let inst_root_dir = paths.instances_dir.join(&inst.id);

    let job_id = Uuid::now_v7().to_string();
    let modpack_meta = build_instance_modpack_meta(&spec, handle.online_meta.as_ref(), None);
    let meta_json = serde_json::to_string(&modpack_meta)?;
    if let Err(err) = db
        .create_install_job(&InstallJobRow {
            id: job_id.clone(),
            instance_id: Some(inst.id.clone()),
            job_kind: "install_modpack".to_string(),
            state: "running".to_string(),
            rollback_snapshot_id: None,
            payload_json: meta_json.clone(),
            updated_at: unix_timestamp_ms() as i64,
        })
        .await
    {
        let _ = db.delete_instance(&inst.id).await;
        if inst_root_dir.exists() {
            let _ = remove_dir_all_preserving_cas_readonly(&inst_root_dir);
        }
        return Err(err);
    }
    let job_guard = ActiveInstallJobGuard::new(db.clone(), job_id.clone());

    let selected_opts: Option<HashSet<String>> = req
        .selected_optional_paths
        .as_ref()
        .map(|v| v.iter().cloned().collect());

    // Materialize modpack files, CAS resources, writable remote overrides, and 3-way baselines.
    // On ANY failure or cancellation here, atomically clean up the half-built instance.
    let materialize_stage_res: AppResult<(u32, u32, Vec<BlockedFileSpec>, Vec<String>)> = async {
        if spec.min_memory_mb.is_some() || spec.extra_jvm_args.is_some() {
            let mem_mode = if spec.min_memory_mb.is_some() {
                "manual"
            } else {
                &inst.jvm_memory_mode
            };
            let _ = db
                .update_instance_runtime_settings(
                    &inst.id,
                    inst.java_override_path.as_deref(),
                    mem_mode,
                    spec.min_memory_mb.map(i64::from).or(inst.jvm_max_mb),
                    spec.extra_jvm_args
                        .as_deref()
                        .or(inst.extra_jvm_args.as_deref()),
                    &inst.gpu_preference,
                )
                .await;
        }
        db.update_instance_modpack_meta(&inst.id, Some(&meta_json))
            .await?;

        fs::create_dir_all(&game_dir)
            .map_err(|e| AppError::io(format!("创建实例目录 {}", game_dir.display()), e))?;

        let staging_dir = paths
            .store_dir
            .join(".tmp")
            .join(format!("pack_ovr_{}", Uuid::now_v7().simple()));
        let _staging_guard = TempDirDrop(staging_dir.clone());

        let (cas_targets, remote_non_cas, still_blocked, warnings) = materialize_modpack_targets(
            db,
            paths,
            net,
            curseforge_api_key,
            &handle.path,
            &spec,
            selected_opts.as_ref(),
            &job_id,
            &staging_dir,
            false,
            task_node.map(|n| n.as_ref()),
        )
        .await?;

        let mut installed_cas_files = 0u32;
        let total_cas_files = cas_targets.len();
        if let Some(node) = task_node
            && total_cas_files > 0
        {
            node.set_message(format!("正在安装 Mod 文件 (0/{total_cas_files})..."));
        }
        for (idx, target) in cas_targets.iter().enumerate() {
            if let Some(node) = task_node {
                node.checkpoint().await?;
                if (idx + 1).is_multiple_of(20) || idx + 1 == total_cas_files {
                    node.set_message(format!(
                        "正在安装 Mod 文件 ({}/{total_cas_files})...",
                        idx + 1
                    ));
                }
            }
            apply_add_blob_with_state_now(
                db,
                paths,
                &inst.id,
                &game_dir,
                target.domain,
                &target.file_name,
                &target.blob.sha256,
                false,
                "modpack",
                target.default_enabled,
                None,
            )
            .await?;
            installed_cas_files += 1;
        }

        let non_cas_overrides: Vec<ModpackOverrideEntry> = spec
            .overrides
            .iter()
            .filter(|o| !o.route_to_cas)
            .cloned()
            .collect();
        let archive_owned = handle.path.clone();
        let game_dir_owned = game_dir.clone();
        let inst_id_owned = inst.id.clone();
        let pack_ver_owned = modpack_meta.pack_version.clone();
        let task_for_overrides = task_node.cloned();

        let (extracted_overrides, baseline_rows) = tokio::task::spawn_blocking(move || {
            extract_fresh_overrides_and_record_baselines(
                &archive_owned,
                &game_dir_owned,
                &inst_id_owned,
                &pack_ver_owned,
                &non_cas_overrides,
                &remote_non_cas,
                task_for_overrides.as_deref(),
            )
        })
        .await
        .map_err(|e| AppError::Internal(format!("解压覆写文件线程异常: {e}")))??;

        db.replace_override_baselines(&inst.id, &baseline_rows)
            .await?;

        Ok((
            installed_cas_files,
            extracted_overrides,
            still_blocked,
            warnings,
        ))
    }
    .await;

    let (installed_cas_files, extracted_overrides, still_blocked, mut warnings) =
        match materialize_stage_res {
            Ok(v) => v,
            Err(err) => {
                let state = if matches!(err, AppError::Canceled) {
                    "canceled"
                } else {
                    "failed"
                };
                job_guard.fail(state, &err.to_string()).await;
                let _ = db.delete_instance(&inst.id).await;
                if inst_root_dir.exists() {
                    let _ = remove_dir_all_preserving_cas_readonly(&inst_root_dir);
                }
                return Err(err);
            }
        };

    // Optionally provision Vanilla + Mod Loader + Java + Single-JVM Processors
    if req.auto_prepare_runtime {
        let fresh_inst = db.get_instance(&inst.id).await?.unwrap_or(inst.clone());
        if let Err(err) =
            ensure_vanilla_files_ready(net, db, paths, &fresh_inst, &game_dir, task_node).await
        {
            let (stage, job_state) = if matches!(err, AppError::Canceled) {
                ("interrupted", "canceled")
            } else {
                ("failed", "failed")
            };
            let _ = db.update_instance_install_stage(&inst.id, stage).await;
            job_guard.fail(job_state, &err.to_string()).await;
            return Err(err);
        }
    } else {
        db.update_instance_install_stage(&inst.id, "pending_runtime")
            .await?;
    }

    // Start Level-4 blocked watcher after runtime prep succeeds so the 30-minute capture TTL
    // begins right as the capture wizard opens and failures never leak an active watcher.
    let mut blocked_session_id = None;
    let mut blocked_items = Vec::new();
    if !still_blocked.is_empty() {
        let cb = make_instance_capture_callback(
            db.clone(),
            paths.clone(),
            instance_locks.clone(),
            is_running_fn,
            inst.id.clone(),
            game_dir.clone(),
            HashSet::new(),
        );
        let session = blocked_registry.start_session(
            db.clone(),
            paths.clone(),
            Some(inst.id.clone()),
            still_blocked,
            Vec::new(),
            Some(cb),
        );
        blocked_session_id = Some(session.session_id);
        blocked_items = session.items;
        warnings
            .push("整合包内含少量 CurseForge 禁下文件，请通过受限捕获向导完成补齐。".to_string());
    }

    let fresh_inst = db.get_instance(&inst.id).await?.unwrap_or(inst.clone());
    let _ = sync_instance_content(db, paths, &fresh_inst.id, &game_dir, false).await;
    job_guard.complete().await?;

    Ok(InstallModpackResultDto {
        instance_id: fresh_inst.id,
        instance_name: fresh_inst.name,
        installed_cas_files,
        extracted_overrides,
        blocked_session_id,
        blocked_items,
        warnings,
    })
}
