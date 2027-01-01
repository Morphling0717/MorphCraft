use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use core_db::{Database, InstallJobRow};
use core_installer::ensure_vanilla_files_ready;
use core_net::NetClient;
use core_storage::{
    BatchAddBlobSpec, ContentDomain, apply_add_blobs_batch_now, blob_path_for_sha256,
    create_instance_snapshot, disk_path_for_instance_file, sync_instance_content, unlink_cas_entry,
};
use core_types::{
    AppError, AppResult, InstanceLockManager, ResolvedAppPaths, TaskNode, unix_timestamp_ms,
};
use tracing::info;
use uuid::Uuid;

use super::common::{
    ModpackCasTarget, TempDirDrop, build_instance_modpack_meta, domain_and_file_from_rel_path,
    instance_game_dir,
};
use super::component_evolution::{
    evolve_instance_components_if_changed, prevalidate_component_evolution,
};
use super::override_merge::{apply_three_way_override_plan, compute_three_way_override_plan};
use super::source_resolver::resolve_modpack_source_to_archive;
use super::target_materializer::materialize_modpack_targets;
use crate::blocked_watcher::{BlockedDownloadRegistry, make_instance_capture_callback};
use crate::installer::ActiveInstallJobGuard;
use crate::models::{ExecuteModpackUpdateReq, InstanceModpackMeta, ModpackUpdateResultDto};
use crate::modpack::parse_modpack_archive;
use crate::resolver::filename_skeleton;

/// Executes a true 3-way lossless in-place modpack upgrade:
/// - Step 0: Forces an automatic Time Machine protection snapshot (including `modpack_meta` + baselines);
/// - Step 1: Downloads & verifies all incoming CAS blobs + staged remote non-CAS overrides BEFORE mutating disk;
/// - Step 2: Reconciles `instance_files` preserving 100% of `origin='user'`, `version_locked=1`,
///   player `.disabled` preferences, and deferring old-mod removal when replacement is CurseForge-blocked;
/// - Step 3: Executes `Base vs Local vs New` 3-way merge on BOTH archive overrides and remote non-CAS overrides
///   with 100% physical exclusion of `saves/` and hard failure if `.user.bak` cannot be written;
/// - Step 4: Evolves `instance_components` (including OptiFine/LiteLoader, preserving same-MC LWJGL,
///   and stripping stale L3 `custom_patch_json` when a component version changes).
#[allow(clippy::too_many_arguments)]
pub async fn execute_modpack_in_place_update(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    blocked_registry: &BlockedDownloadRegistry,
    instance_locks: &InstanceLockManager,
    is_running_fn: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    curseforge_api_key: Option<String>,
    req: &ExecuteModpackUpdateReq,
    is_running: bool,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<ModpackUpdateResultDto> {
    if is_running {
        return Err(AppError::Validation(
            "游戏运行中，请先关闭游戏再更新整合包。".to_string(),
        ));
    }

    let inst = db
        .get_instance(&req.instance_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未找到待升级实例 ({})", req.instance_id)))?;
    let prior_stage = inst.install_stage.clone();
    let game_dir = instance_game_dir(&inst, paths);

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
    prevalidate_component_evolution(db, &inst, &spec).await?;

    let old_meta: Option<InstanceModpackMeta> = inst
        .modpack_meta_json
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok());
    let old_ver_label = old_meta
        .as_ref()
        .map(|m| m.pack_version.clone())
        .unwrap_or_else(|| "旧版本".to_string());

    let job_id = Uuid::now_v7().to_string();
    db.create_install_job(&InstallJobRow {
        id: job_id.clone(),
        instance_id: Some(inst.id.clone()),
        job_kind: "update_modpack".to_string(),
        state: "running".to_string(),
        rollback_snapshot_id: None,
        payload_json: serde_json::to_string(req).unwrap_or_else(|_| "{}".to_string()),
        updated_at: unix_timestamp_ms() as i64,
    })
    .await?;
    let job_guard = ActiveInstallJobGuard::new(db.clone(), job_id.clone());

    let mut disk_mutation_started = false;
    let work_res: AppResult<ModpackUpdateResultDto> = async {
        let _ = sync_instance_content(db, paths, &inst.id, &game_dir, false).await;

        // Step 0: Mandatory pre-upgrade Time Machine protection snapshot
        let snapshot_reason = format!(
            "[自动保护] 整合包升级 {} -> {} 前备份",
            old_ver_label, spec.version
        );
        let backup_snap =
            create_instance_snapshot(db, paths, &inst, &game_dir, &snapshot_reason, false).await?;
        db.set_install_job_rollback_snapshot(&job_id, &backup_snap.id, unix_timestamp_ms() as i64)
            .await?;

        // Step 1: Download & ingest ALL incoming CAS resources + stage remote non-CAS overrides FIRST
        let staging_dir = paths
            .store_dir
            .join(".tmp")
            .join(format!("pack_upd_{}", Uuid::now_v7().simple()));
        let _staging_guard = TempDirDrop(staging_dir.clone());

        let selected_opts: Option<HashSet<String>> = req
            .selected_optional_paths
            .as_ref()
            .map(|v| v.iter().cloned().collect());
        let (new_cas_targets, remote_non_cas, raw_still_blocked, mut warnings) =
            materialize_modpack_targets(
                db,
                paths,
                net,
                curseforge_api_key,
                &handle.path,
                &spec,
                selected_opts.as_ref(),
                &job_id,
                &staging_dir,
                true,
                task_node.map(|n| n.as_ref()),
            )
            .await?;

        // Step 2: 3-Source CAS Reconciliation (`origin='modpack'` vs `origin='user'` vs `version_locked`)
        if let Some(node) = task_node {
            node.checkpoint().await?;
        }
        db.update_instance_install_stage(&inst.id, "updating")
            .await?;
        disk_mutation_started = true;

        let existing_rows = db.list_instance_files_with_blobs(&inst.id, None).await?;

        let mut user_files_preserved = 0u32;
        let mut locked_files_preserved = 0u32;
        let mut user_mod_ids: HashSet<String> = HashSet::new();
        let mut locked_paths_lower: HashSet<String> = HashSet::new();
        let mut locked_mod_ids: HashSet<String> = HashSet::new();
        let mut locked_upstream_keys: HashSet<(String, String)> = HashSet::new();
        let mut locked_skeletons: HashSet<(ContentDomain, String)> = HashSet::new();

        let mut disabled_upstream_keys: HashSet<(String, String)> = HashSet::new();
        let mut disabled_mod_ids: HashSet<String> = HashSet::new();
        let mut disabled_skeletons: HashSet<(ContentDomain, String)> = HashSet::new();

        let mut old_unlocked_modpack: Vec<core_db::InstanceContentJoinedRow> = Vec::new();
        let mut old_unlocked_by_path: HashMap<String, String> = HashMap::new();
        let mut old_unlocked_mod_ids: HashSet<String> = HashSet::new();
        let mut old_unlocked_skeletons: HashSet<(ContentDomain, String)> = HashSet::new();

        for row in existing_rows {
            if row.file.origin != "modpack" {
                user_files_preserved += 1;
                if let Some(mid) = row.blob.mod_id.as_deref() {
                    user_mod_ids.insert(mid.to_ascii_lowercase());
                }
                continue;
            }

            let rel_lower = row.file.relative_path.to_ascii_lowercase();
            let (domain, fname) = domain_and_file_from_rel_path(&row.file.relative_path);
            let skel = filename_skeleton(&fname);

            if row.file.version_locked {
                locked_files_preserved += 1;
                locked_paths_lower.insert(rel_lower);
                if let Some(mid) = row.blob.mod_id.as_deref() {
                    locked_mod_ids.insert(mid.to_ascii_lowercase());
                }
                if skel.len() >= 4 {
                    locked_skeletons.insert((domain, skel));
                }
                if let (Some(src), Some(pid)) = (
                    row.blob.upstream_source.as_deref(),
                    row.blob.upstream_project_id.as_deref(),
                ) && matches!(src.to_ascii_lowercase().as_str(), "modrinth" | "curseforge")
                {
                    locked_upstream_keys.insert((src.to_ascii_lowercase(), pid.to_string()));
                }
                continue;
            }

            if !row.file.enabled {
                if let (Some(src), Some(pid)) = (
                    row.blob.upstream_source.as_deref(),
                    row.blob.upstream_project_id.as_deref(),
                ) && matches!(src.to_ascii_lowercase().as_str(), "modrinth" | "curseforge")
                {
                    disabled_upstream_keys.insert((src.to_ascii_lowercase(), pid.to_string()));
                }
                if let Some(mid) = row.blob.mod_id.as_deref() {
                    disabled_mod_ids.insert(mid.to_ascii_lowercase());
                }
                if skel.len() >= 4 {
                    disabled_skeletons.insert((domain, skel.clone()));
                }
            }

            old_unlocked_by_path.insert(rel_lower, row.file.blob_sha256.clone());
            if let Some(mid) = row.blob.mod_id.as_deref() {
                old_unlocked_mod_ids.insert(mid.to_ascii_lowercase());
            }
            if skel.len() >= 4 {
                old_unlocked_skeletons.insert((domain, skel));
            }
            old_unlocked_modpack.push(row);
        }

        let mut still_blocked = Vec::new();
        let mut deferred_old_paths_lower: HashSet<String> = HashSet::new();
        let mut disabled_states_preserved = 0u32;

        for mut bspec in raw_still_blocked {
            let rel_lower = bspec.target_relative_path.to_ascii_lowercase();
            let (b_domain, _) = domain_and_file_from_rel_path(&bspec.target_relative_path);
            let skel = filename_skeleton(&bspec.file_name);
            let cf_key = ("curseforge".to_string(), bspec.project_id.clone());

            if locked_paths_lower.contains(&rel_lower)
                || locked_upstream_keys.contains(&cf_key)
                || (skel.len() >= 4 && locked_skeletons.contains(&(b_domain, skel.clone())))
                || (b_domain == ContentDomain::Mods
                    && skel.len() == 3
                    && locked_mod_ids.contains(&skel))
            {
                info!(
                    file_name = %bspec.file_name,
                    "Skipped CurseForge blocked file because old version is version_locked"
                );
                continue;
            }

            if disabled_upstream_keys.contains(&cf_key)
                || (skel.len() >= 4 && disabled_skeletons.contains(&(b_domain, skel.clone())))
                || (b_domain == ContentDomain::Mods
                    && skel.len() == 3
                    && disabled_mod_ids.contains(&skel))
            {
                bspec.target_enabled = false;
                disabled_states_preserved += 1;
            }

            if let Some(old_row) = old_unlocked_modpack.iter().find(|r| {
                let r_matches_cf = r
                    .blob
                    .upstream_source
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case("curseforge"))
                    && r.blob.upstream_project_id.as_deref() == Some(bspec.project_id.as_str());
                let (r_domain, r_fname) = domain_and_file_from_rel_path(&r.file.relative_path);
                let r_skel = filename_skeleton(&r_fname);
                r_matches_cf
                    || (r_domain == b_domain && skel.len() >= 4 && r_skel == skel)
                    || (b_domain == ContentDomain::Mods
                        && r_domain == ContentDomain::Mods
                        && skel.len() == 3
                        && r.blob
                            .mod_id
                            .as_deref()
                            .is_some_and(|m| m.eq_ignore_ascii_case(&skel)))
            }) {
                deferred_old_paths_lower.insert(old_row.file.relative_path.to_ascii_lowercase());
                bspec.replace_old_relative_path = Some(old_row.file.relative_path.clone());
            }

            still_blocked.push(bspec);
        }

        let incoming_by_path: HashMap<String, &ModpackCasTarget> = new_cas_targets
            .iter()
            .map(|t| (t.relative_path.to_ascii_lowercase(), t))
            .collect();

        let mut mods_removed = 0u32;
        for old_row in &old_unlocked_modpack {
            let rel_lower = old_row.file.relative_path.to_ascii_lowercase();
            if deferred_old_paths_lower.contains(&rel_lower) {
                continue;
            }
            if let Some(incoming) = incoming_by_path.get(&rel_lower)
                && incoming.blob.sha256 == old_row.file.blob_sha256
            {
                continue;
            }
            let old_blob_path = blob_path_for_sha256(&paths.store_dir, &old_row.file.blob_sha256);
            let disk = disk_path_for_instance_file(
                &game_dir,
                &old_row.file.relative_path,
                old_row.file.enabled,
            );
            if disk.exists() {
                unlink_cas_entry(&disk, Some(&old_blob_path))?;
            }
            let alt_disk = disk_path_for_instance_file(
                &game_dir,
                &old_row.file.relative_path,
                !old_row.file.enabled,
            );
            if alt_disk.exists() {
                unlink_cas_entry(&alt_disk, Some(&old_blob_path))?;
            }
            db.delete_instance_file(&inst.id, &old_row.file.relative_path)
                .await?;

            let old_mid = old_row.blob.mod_id.as_deref().map(str::to_ascii_lowercase);
            let (old_domain, old_fname) = domain_and_file_from_rel_path(&old_row.file.relative_path);
            let old_skel = filename_skeleton(&old_fname);
            let has_successor = new_cas_targets.iter().any(|t| {
                t.relative_path
                    .eq_ignore_ascii_case(&old_row.file.relative_path)
                    || (old_mid.is_some()
                        && t.blob.mod_id.as_deref().map(str::to_ascii_lowercase) == old_mid)
                    || (t.domain == old_domain
                        && old_skel.len() >= 4
                        && filename_skeleton(&t.file_name) == old_skel)
            });
            if !has_successor {
                mods_removed += 1;
            }
        }

        let mut mods_added = 0u32;
        let mut mods_updated = 0u32;
        let mut batch_add_specs: Vec<BatchAddBlobSpec> = Vec::with_capacity(new_cas_targets.len());

        for target in &new_cas_targets {
            if let Some(node) = task_node {
                node.checkpoint().await?;
            }
            let rel_lower = target.relative_path.to_ascii_lowercase();
            let skel = filename_skeleton(&target.file_name);
            let mid_lower = target.blob.mod_id.as_deref().map(str::to_ascii_lowercase);
            let upstream_key = target
                .blob
                .upstream_source
                .as_deref()
                .zip(target.blob.upstream_project_id.as_deref())
                .filter(|(s, _)| {
                    matches!(s.to_ascii_lowercase().as_str(), "modrinth" | "curseforge")
                })
                .map(|(s, p)| (s.to_ascii_lowercase(), p.to_string()));

            let hits_locked = locked_paths_lower.contains(&rel_lower)
                || mid_lower
                    .as_deref()
                    .is_some_and(|m| locked_mod_ids.contains(m))
                || upstream_key
                    .as_ref()
                    .is_some_and(|k| locked_upstream_keys.contains(k))
                || (skel.len() >= 4 && locked_skeletons.contains(&(target.domain, skel.clone())));
            if hits_locked {
                info!(
                    path = %target.relative_path,
                    "Preserved version-locked modpack resource during in-place update"
                );
                continue;
            }

            if old_unlocked_by_path
                .get(&rel_lower)
                .is_some_and(|sha| sha == &target.blob.sha256)
            {
                continue;
            }

            let inherited_disabled = upstream_key
                .as_ref()
                .is_some_and(|k| disabled_upstream_keys.contains(k))
                || mid_lower
                    .as_deref()
                    .is_some_and(|m| disabled_mod_ids.contains(m))
                || (skel.len() >= 4
                    && disabled_skeletons.contains(&(target.domain, skel.clone())));

            let collides_with_user_mod = mid_lower
                .as_deref()
                .is_some_and(|m| user_mod_ids.contains(m));

            let effective_enabled = if collides_with_user_mod {
                warnings.push(format!(
                    "检测到您已自行安装过同 ID 模组 ({})，新版随包文件 {} 已自动置为禁用 (.disabled) 以防双版本启动崩溃。",
                    mid_lower.as_deref().unwrap_or(""),
                    target.file_name
                ));
                false
            } else if inherited_disabled {
                disabled_states_preserved += 1;
                false
            } else {
                target.default_enabled
            };

            batch_add_specs.push(BatchAddBlobSpec {
                domain: target.domain,
                file_name: target.file_name.clone(),
                blob_sha256: target.blob.sha256.clone(),
                force_copy: false,
                origin: "modpack".to_string(),
                enabled: effective_enabled,
                version_locked_override: None,
            });

            let was_upgrade = old_unlocked_by_path.contains_key(&rel_lower)
                || mid_lower
                    .as_deref()
                    .is_some_and(|m| old_unlocked_mod_ids.contains(m))
                || (skel.len() >= 4
                    && old_unlocked_skeletons.contains(&(target.domain, skel)));
            if was_upgrade {
                mods_updated += 1;
            } else {
                mods_added += 1;
            }
        }

        if !batch_add_specs.is_empty() {
            apply_add_blobs_batch_now(db, paths, &inst.id, &game_dir, &batch_add_specs).await?;
        }

        // Step 3: True 3-Way Override Merge (`Base vs Local vs New`) for archive AND remote non-CAS overrides
        let baselines = db.list_override_baselines(&inst.id).await?;
        let archive_owned = handle.path.clone();
        let game_dir_owned = game_dir.clone();
        let inst_id_owned = inst.id.clone();
        let pack_ver_owned = spec.version.clone();
        let spec_overrides = spec.overrides.clone();

        let (overrides_updated, overrides_preserved_user, conflict_backup_files, new_baselines) =
            tokio::task::spawn_blocking(move || -> AppResult<_> {
                let override_plan = compute_three_way_override_plan(
                    &archive_owned,
                    &game_dir_owned,
                    &spec_overrides,
                    &remote_non_cas,
                    &baselines,
                )?;
                apply_three_way_override_plan(
                    &archive_owned,
                    &game_dir_owned,
                    &inst_id_owned,
                    &pack_ver_owned,
                    &override_plan,
                )
            })
            .await
            .map_err(|e| AppError::Internal(format!("执行三向覆写合并线程异常: {e}")))??;

        db.replace_override_baselines(&inst.id, &new_baselines)
            .await?;

        // Step 4: Component Stack Evolution
        let mc_or_loader_changed =
            evolve_instance_components_if_changed(db, paths, &inst, &spec, &mut warnings).await?;

        let new_meta =
            build_instance_modpack_meta(&spec, handle.online_meta.as_ref(), old_meta.as_ref());
        let new_meta_json = serde_json::to_string(&new_meta)?;
        db.update_instance_modpack_and_version(&inst.id, &spec.mc_version, Some(&new_meta_json))
            .await?;

        if mc_or_loader_changed {
            if req.auto_prepare_runtime {
                let updated_inst = db.get_instance(&inst.id).await?.unwrap_or(inst.clone());
                ensure_vanilla_files_ready(net, db, paths, &updated_inst, &game_dir, task_node)
                    .await?;
            } else {
                db.update_instance_install_stage(&inst.id, "pending_runtime")
                    .await?;
            }
        } else {
            let restored_stage = if prior_stage == "updating" {
                "ready"
            } else {
                prior_stage.as_str()
            };
            db.update_instance_install_stage(&inst.id, restored_stage)
                .await?;
        }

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
                user_mod_ids,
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
                .push("升级包内含少量 CurseForge 禁下文件，请通过受限捕获向导完成补齐。".to_string());
        }

        let updated_inst = db.get_instance(&inst.id).await?.unwrap_or(inst.clone());
        let _ = sync_instance_content(db, paths, &updated_inst.id, &game_dir, false).await;

        Ok(ModpackUpdateResultDto {
            instance_id: updated_inst.id,
            backup_snapshot_id: backup_snap.id,
            applied_version: spec.version,
            mods_added,
            mods_updated,
            mods_removed,
            user_files_preserved,
            locked_files_preserved,
            disabled_states_preserved,
            overrides_updated,
            overrides_preserved_user,
            conflict_backup_files,
            saves_untouched: true,
            blocked_session_id,
            blocked_items,
            warnings,
        })
    }
    .await;

    match work_res {
        Ok(res) => {
            job_guard.complete().await?;
            Ok(res)
        }
        Err(err) => {
            let (stage, job_state) = if matches!(err, AppError::Canceled) {
                ("interrupted", "canceled")
            } else {
                ("failed", "failed")
            };
            if disk_mutation_started {
                let _ = db.update_instance_install_stage(&inst.id, stage).await;
            }
            job_guard.fail(job_state, &err.to_string()).await;
            Err(err)
        }
    }
}
