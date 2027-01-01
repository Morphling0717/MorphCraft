use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use core_db::{Database, InstanceFileRow};
use core_installer::{
    create_modded_instance_record_with_id, invalidate_instance_install_lock,
    prepare_instance_environment,
};
use core_modplatform::instance_game_dir;
use core_net::{DownloadRequest, ExpectedHash, NetClient, prepend_mcim_candidates_for_urls};
use core_storage::{
    ScopedInstallJobPin, blob_path_for_sha256, create_instance_snapshot,
    disk_path_for_instance_file, materialize_blob_to_instance,
    remove_dir_all_preserving_cas_readonly, sync_instance_content, unlink_cas_entry,
};
use core_types::{
    AppError, AppResult, InstanceLockManager, ResolvedAppPaths, TaskNode, unix_timestamp_ms,
};
use futures_util::stream::{self, StreamExt};
use tracing::{info, warn};
use uuid::Uuid;

use super::io_helpers::{
    allocate_unique_instance_name, atomic_replace_config_file, build_component_rows_from_manifest,
    build_modded_spec_from_manifest, fetch_file_via_p2p_chunks, ingest_staged_cas_file,
    prune_unlisted_script_files, unlink_case_variant_siblings_in_dir,
};
use super::planner::{ResolvedPublicDownload, plan_sync};
use super::{ExecuteP2pSyncReq, P2pChunkFetcher, P2pSyncResultDto};
use crate::sync::manifest::{RoomSyncFileEntry, RoomSyncManifest, validate_room_manifest};
use crate::sync::sandbox::ensure_no_symlink_along_ancestors;

/// Executes the 3-tier differential room environment sync through all 5 Zero-Trust Iron Gates,
/// holding `InstanceLockManager` and a transient `ScopedInstallJobPin` across the entire transfer
/// so concurrent `gc_cas_blobs(0)` can never evict newly ingested P2P blobs before commit.
#[allow(clippy::too_many_arguments)]
pub async fn execute_p2p_environment_sync(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    locks: &InstanceLockManager,
    cf_api_key: Option<String>,
    manifest: &RoomSyncManifest,
    req: &ExecuteP2pSyncReq,
    fetcher: Arc<dyn P2pChunkFetcher>,
    is_instance_running: impl Fn(&str) -> bool,
    task: Option<&Arc<TaskNode>>,
    skip_online_lookup: bool,
) -> AppResult<P2pSyncResultDto> {
    validate_room_manifest(manifest)?;

    let owner = Uuid::now_v7();
    Box::pin(locks.scope_owner(owner, async {
            let (existing_target, existing_lock) = match req.target_instance_id.as_deref() {
                Some(id) => {
                    if is_instance_running(id) {
                        return Err(AppError::InstanceBusy {
                            instance_id: id.to_string(),
                            reason: "该版本正在运行中，请先关闭游戏再同步房主环境".to_string(),
                        });
                    }
                    let lock = locks.try_acquire(id, "联机环境同步")?;
                    let inst = db
                        .get_instance(id)
                        .await?
                        .ok_or_else(|| AppError::Validation(format!("找不到目标版本：{id}")))?;
                    let gdir = instance_game_dir(&inst, paths);
                    let _ = sync_instance_content(db, paths, &inst.id, &gdir, false).await;
                    (Some(inst), Some(lock))
                }
                None => (None, None),
            };

            let job_pin = ScopedInstallJobPin::acquire(db, None, "p2p_sync").await?;

            let work_res: AppResult<P2pSyncResultDto> = async {
                if let Some(t) = task {
                    t.set_message("正在分析房主环境差异并匹配本地缓存...");
                }

                let plan = plan_sync(
                    db,
                    paths,
                    net,
                    cf_api_key,
                    manifest,
                    existing_target.as_ref(),
                    Some(job_pin.job_id()),
                    skip_online_lookup,
                )
                .await?;

                // Gate 4: Explicit Guest confirmation required before pulling unverified custom `.jar` mods
                if !plan.unverified_custom_jars.is_empty() && !req.allow_unverified_jars {
                    let names: Vec<&str> = plan
                        .unverified_custom_jars
                        .iter()
                        .take(5)
                        .map(|j| j.file_name.as_str())
                        .collect();
                    return Err(AppError::Validation(format!(
                        "房主包含 {} 个未在 Modrinth/CurseForge 收录的自制 Mod（{}），请先勾选确认信任后再继续同步。",
                        plan.unverified_custom_jars.len(),
                        names.join("、")
                    )));
                }

                let staging_dir = paths
                    .store_dir
                    .join("caches")
                    .join("p2p_staging")
                    .join(Uuid::now_v7().simple().to_string());
                fs::create_dir_all(&staging_dir)
                    .map_err(|e| AppError::io("创建联机同步暂存目录", e))?;
                struct StagingCleanup(PathBuf);
                impl Drop for StagingCleanup {
                    fn drop(&mut self) {
                        let _ = fs::remove_dir_all(&self.0);
                    }
                }
                let _staging_guard = StagingCleanup(staging_dir.clone());

                let mut mirror_downloaded_files = 0u32;
                let mut p2p_transferred_files = 0u32;
                let mut fallback_p2p_cas: Vec<RoomSyncFileEntry> = Vec::new();

                // Tier 2: Concurrent public mirror downloads BEFORE mutating target instance!
                if !plan.public_downloads.is_empty() {
                    if let Some(t) = task {
                        t.set_message(format!(
                            "正在从国内镜像并发下载 {} 个公开资源...",
                            plan.public_downloads.len()
                        ));
                    }
                    let pref = net.mirror_preference();
                    let stage_ref = &staging_dir;
                    let results: Vec<(
                        RoomSyncFileEntry,
                        ResolvedPublicDownload,
                        AppResult<PathBuf>,
                    )> = stream::iter(plan.public_downloads.into_iter().enumerate())
                        .map(|(idx, (entry, dl))| async move {
                            let dst = stage_ref.join(format!("mirror_{idx:04}.bin"));
                            let candidates = prepend_mcim_candidates_for_urls(
                                std::slice::from_ref(&dl.url),
                                pref,
                            );
                            let dl_req = DownloadRequest {
                                candidates,
                                destination: dst.clone(),
                                expected_hash: Some(ExpectedHash::Sha256(entry.sha256.clone())),
                                expected_size: Some(entry.file_size),
                                is_long_tail: false,
                            };
                            let res = net
                                .download_file(&dl_req, task.map(|t| (t.as_ref(), None)))
                                .await
                                .map(|_| dst);
                            (entry, dl, res)
                        })
                        .buffer_unordered(8)
                        .collect()
                        .await;

                    for (entry, dl, res) in results {
                        match res {
                            Ok(staged_path) => {
                                ingest_staged_cas_file(
                                    db,
                                    paths,
                                    &staged_path,
                                    &entry,
                                    dl.source,
                                    dl.project_id.as_deref(),
                                    dl.file_id.as_deref(),
                                    Some(job_pin.job_id()),
                                )
                                .await?;
                                mirror_downloaded_files += 1;
                            }
                            Err(err) => {
                                warn!(
                                    file = %entry.relative_path,
                                    error = %err,
                                    "Mirror download failed; falling back to SHA-256 verified P2P transfer"
                                );
                                fallback_p2p_cas.push(entry);
                            }
                        }
                    }
                }

                // Tier 3A: P2P resumable chunk transfer for approved custom CAS files & mirror fallbacks
                let all_p2p_cas: Vec<RoomSyncFileEntry> = plan
                    .p2p_cas_files
                    .into_iter()
                    .chain(fallback_p2p_cas)
                    .collect();
                for (idx, entry) in all_p2p_cas.iter().enumerate() {
                    if let Some(t) = task {
                        t.checkpoint().await?;
                        t.set_message(format!(
                            "正在经 P2P 通道同步资源 ({}/{})：{}",
                            idx + 1,
                            all_p2p_cas.len(),
                            entry.relative_path
                        ));
                    }
                    let staged = staging_dir.join(format!("p2p_cas_{idx:04}.part"));
                    fetch_file_via_p2p_chunks(
                        fetcher.as_ref(),
                        entry,
                        &staged,
                        task.map(Arc::as_ref),
                    )
                    .await?;
                    ingest_staged_cas_file(
                        db,
                        paths,
                        &staged,
                        entry,
                        "p2p_sync",
                        None,
                        None,
                        Some(job_pin.job_id()),
                    )
                    .await?;
                    p2p_transferred_files += 1;
                }

                // Tier 3B: 6-way pipelined P2P chunk transfer for Host config/kubejs/scripts files
                let total_cfg_files = plan.p2p_config_files.len();
                let stage_cfg_ref = &staging_dir;
                let fetcher_ref = fetcher.as_ref();
                let cfg_results: Vec<AppResult<(RoomSyncFileEntry, PathBuf)>> =
                    stream::iter(plan.p2p_config_files.into_iter().enumerate())
                        .map(|(idx, entry)| async move {
                            if let Some(t) = task {
                                t.checkpoint().await?;
                                t.set_message(format!(
                                    "正在同步房主配置 ({}/{total_cfg_files})：{}",
                                    idx + 1,
                                    entry.relative_path
                                ));
                            }
                            let staged = stage_cfg_ref.join(format!("p2p_cfg_{idx:04}.part"));
                            fetch_file_via_p2p_chunks(
                                fetcher_ref,
                                &entry,
                                &staged,
                                task.map(Arc::as_ref),
                            )
                            .await?;
                            Ok((entry, staged))
                        })
                        .buffer_unordered(6)
                        .collect()
                        .await;

                let mut staged_configs: Vec<(RoomSyncFileEntry, PathBuf)> =
                    Vec::with_capacity(total_cfg_files);
                for res in cfg_results {
                    staged_configs.push(res?);
                    p2p_transferred_files += 1;
                }

                // Gate 5: All transfers verified! Now snapshot / create target instance and commit atomically.
                let (instance, created_new_instance, _lock_guard, backup_snapshot_id) =
                    if let Some(existing) = existing_target {
                        let gdir = instance_game_dir(&existing, paths);
                        if let Some(t) = task {
                            t.set_message("正在创建同步前自动备份...");
                        }
                        let snap = create_instance_snapshot(
                            db,
                            paths,
                            &existing,
                            &gdir,
                            "[自动保护] 联机同步房主环境前备份",
                            false,
                        )
                        .await?;

                        let new_comps = build_component_rows_from_manifest(&existing.id, manifest);
                        if !new_comps.is_empty() {
                            db.update_instance_mc_version_and_components(
                                &existing.id,
                                &manifest.mc_version,
                                &new_comps,
                            )
                            .await?;
                            invalidate_instance_install_lock(paths, &existing.id);
                        }
                        let refreshed = db.get_instance(&existing.id).await?.unwrap_or(existing);
                        (refreshed, false, existing_lock, Some(snap.id))
                    } else {
                        let new_id = Uuid::now_v7().to_string();
                        let lock = locks.try_acquire(&new_id, "创建联机同步版本")?;
                        let desired_name = req
                            .new_instance_name
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("{} (联机)", manifest.instance_name));
                        let unique_name = allocate_unique_instance_name(db, &desired_name).await?;
                        let spec = build_modded_spec_from_manifest(&unique_name, manifest);
                        let created =
                            create_modded_instance_record_with_id(db, paths, &spec, Some(new_id))
                                .await?;
                        (created, true, Some(lock), None)
                    };

                let game_dir = instance_game_dir(&instance, paths);
                let inst_root_dir = paths.instances_dir.join(&instance.id);

                let commit_res: AppResult<u32> = async {
                    fs::create_dir_all(&game_dir)
                        .map_err(|e| AppError::io("创建联机版本目录", e))?;

                    if let Some(t) = task {
                        t.set_message("正在校验沙箱路径并应用同步文件...");
                    }

                    let mut removed_files = 0u32;
                    for obsolete_rel in &plan.to_remove_cas_paths {
                        if ensure_no_symlink_along_ancestors(&game_dir, obsolete_rel).is_ok() {
                            let p_en = disk_path_for_instance_file(&game_dir, obsolete_rel, true);
                            let p_dis = disk_path_for_instance_file(&game_dir, obsolete_rel, false);
                            let _ = unlink_cas_entry(&p_en, None);
                            let _ = unlink_cas_entry(&p_dis, None);
                        }
                        db.delete_instance_file(&instance.id, obsolete_rel).await?;
                        removed_files += 1;
                    }

                    let now_ms = unix_timestamp_ms() as i64;
                    for entry in manifest.files.iter().filter(|e| e.is_cas_domain) {
                        ensure_no_symlink_along_ancestors(&game_dir, &entry.relative_path)?;
                        let dst = game_dir.join(&entry.relative_path);
                        let disabled_alias =
                            disk_path_for_instance_file(&game_dir, &entry.relative_path, false);
                        if disabled_alias.exists() {
                            let _ = unlink_cas_entry(&disabled_alias, None);
                        }
                        unlink_case_variant_siblings_in_dir(&dst);

                        let blob_path = blob_path_for_sha256(&paths.store_dir, &entry.sha256);
                        if !blob_path.is_file() {
                            return Err(AppError::Internal(format!(
                                "CAS 物理文件缺失：{} ({})",
                                entry.relative_path, entry.sha256
                            )));
                        }
                        let link_mode = materialize_blob_to_instance(&blob_path, &dst, false)?;
                        db.upsert_instance_file(&InstanceFileRow {
                            instance_id: instance.id.clone(),
                            relative_path: entry.relative_path.clone(),
                            blob_sha256: entry.sha256.clone(),
                            link_mode: link_mode.as_str().to_string(),
                            enabled: true,
                            origin: "p2p_sync".to_string(),
                            version_locked: false,
                            updated_at: now_ms,
                        })
                        .await?;
                    }

                    if !created_new_instance {
                        let desired_non_cas_lower: HashSet<String> = manifest
                            .files
                            .iter()
                            .filter(|e| !e.is_cas_domain)
                            .map(|e| e.relative_path.to_ascii_lowercase())
                            .collect();
                        prune_unlisted_script_files(&game_dir, &desired_non_cas_lower);
                    }

                    for (entry, staged_path) in staged_configs {
                        ensure_no_symlink_along_ancestors(&game_dir, &entry.relative_path)?;
                        let dst = game_dir.join(&entry.relative_path);
                        if let Some(parent) = dst.parent() {
                            fs::create_dir_all(parent)
                                .map_err(|e| AppError::io("创建配置子目录", e))?;
                            ensure_no_symlink_along_ancestors(&game_dir, &entry.relative_path)?;
                        }
                        unlink_case_variant_siblings_in_dir(&dst);
                        atomic_replace_config_file(&staged_path, &dst)?;
                    }

                    db.set_instance_peer_sync_fingerprint(
                        &instance.id,
                        Some(&manifest.fingerprint_sha256),
                    )
                    .await?;

                    Ok(removed_files)
                }
                .await;

                let removed_files = match commit_res {
                    Ok(v) => v,
                    Err(err) => {
                        if created_new_instance {
                            let _ = db.delete_instance(&instance.id).await;
                            if inst_root_dir.exists() {
                                let _ = remove_dir_all_preserving_cas_readonly(&inst_root_dir);
                            }
                        }
                        return Err(err);
                    }
                };

                if req.prepare_game_runtime {
                    if let Some(t) = task {
                        t.set_message("正在补齐 Minecraft 核心与加载器运行环境...");
                    }
                    if let Err(err) =
                        prepare_instance_environment(net, db, paths, &instance, &game_dir, task)
                            .await
                    {
                        let stage = if matches!(err, AppError::Canceled) {
                            "interrupted"
                        } else {
                            "failed"
                        };
                        let _ = db.update_instance_install_stage(&instance.id, stage).await;
                        return Err(err);
                    }
                } else if created_new_instance {
                    db.update_instance_install_stage(&instance.id, "pending_runtime")
                        .await?;
                }

                let _ = sync_instance_content(db, paths, &instance.id, &game_dir, false).await;
                db.set_instance_peer_sync_fingerprint(
                    &instance.id,
                    Some(&manifest.fingerprint_sha256),
                )
                .await?;

                info!(
                    instance_id = %instance.id,
                    cas_reused = plan.cas_hits.len(),
                    mirror_downloaded_files,
                    p2p_transferred_files,
                    removed_files,
                    "Completed zero-trust P2P room environment sync"
                );

                Ok(P2pSyncResultDto {
                    instance_id: instance.id,
                    instance_name: instance.name,
                    created_new_instance,
                    backup_snapshot_id,
                    cas_reused_files: plan.cas_hits.len() as u32,
                    mirror_downloaded_files,
                    p2p_transferred_files,
                    removed_files,
                    fingerprint_sha256: manifest.fingerprint_sha256.clone(),
                })
            }
            .await;

            job_pin.finish(db, work_res.is_ok()).await;
            work_res
        }))
        .await
}
