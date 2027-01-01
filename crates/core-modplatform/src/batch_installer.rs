use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_db::{CasBlobRow, Database, InstallJobRow};
use core_net::NetClient;
use core_storage::{
    BatchAddBlobSpec, PendingMutation, apply_add_blobs_batch_now, remove_instance_file,
};
use core_types::{
    AppError, AppResult, InstanceLockManager, ResolvedAppPaths, TaskNode, unix_timestamp_ms,
};
use futures_util::stream::{self, StreamExt};
use tracing::{info, warn};
use uuid::Uuid;

use crate::blocked_watcher::{
    BlockedDownloadRegistry, BlockedFileSpec, make_instance_capture_callback,
    resolve_blocked_files_tier1_and_2,
};
use crate::installer::{
    ActiveInstallJobGuard, download_and_ingest_platform_file, sanitize_platform_filename_for_domain,
};
use crate::models::{
    InstallBatchPlatformResourcesReq, InstallPlatformResourceReportDto, PlatformSource,
    ResourceKind,
};
use crate::resolver::{ResolvedDownloadEntry, resolve_batch_resource_install_plan};

/// Installs `1..=N` queued resources from the Enchanting Staging Tray into a target instance
/// in a single transactionally-tracked job:
/// - Merges and deduplicates all shared `Required` dependencies across Modrinth and CurseForge;
/// - Downloads & ingests CAS blobs with 6-way bounded concurrency (0 network traffic on CAS hits);
/// - Consolidates any CurseForge blocked files into one Tier-1/2 resolution + capture session;
/// - Auto-replaces unlocked previous versions of the same project/`mod_id` while preserving
///   enabled/disabled state and migrating shader `.zip.txt` configs.
#[allow(clippy::too_many_arguments)]
pub async fn install_batch_platform_resources(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    blocked_registry: &BlockedDownloadRegistry,
    instance_locks: &InstanceLockManager,
    is_running_fn: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    curseforge_api_key: Option<String>,
    req: &InstallBatchPlatformResourcesReq,
    game_dir: &Path,
    is_running: bool,
    task_node: Option<&TaskNode>,
) -> AppResult<InstallPlatformResourceReportDto> {
    let target_domain = req
        .kind
        .content_domain()
        .ok_or_else(|| AppError::Validation("整合包请单独点击安装".to_string()))?;

    let inst = db
        .get_instance(&req.instance_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未找到目标版本 ({})", req.instance_id)))?;
    let is_liteloader = inst.primary_loader.eq_ignore_ascii_case("liteloader");

    let graph = resolve_batch_resource_install_plan(
        db,
        net,
        curseforge_api_key,
        &req.instance_id,
        req.kind,
        &req.items,
        req.include_dependencies,
    )
    .await?;

    let existing_domain_rows = db
        .list_instance_files_with_blobs(&req.instance_id, Some(target_domain.as_dir_name()))
        .await?;

    let find_existing_project_match = |platform: PlatformSource, project_id: &str| {
        existing_domain_rows
            .iter()
            .find(|r| {
                !r.file.version_locked
                    && r.file.origin != "modpack"
                    && r.blob
                        .upstream_source
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(platform.as_str()))
                    && r.blob.upstream_project_id.as_deref() == Some(project_id)
            })
            .map(|r| (r.file.relative_path.clone(), r.file.enabled))
    };

    let mut warnings = graph.plan.warnings;
    let mut skipped_already_installed = 0u32;
    let mut to_download: Vec<ResolvedDownloadEntry> = Vec::new();
    let mut blocked_specs: Vec<BlockedFileSpec> = Vec::new();

    for entry in graph.entries {
        if entry.dto.already_installed && !entry.dto.is_root {
            skipped_already_installed += 1;
            continue;
        }
        let clean_name = sanitize_platform_filename_for_domain(
            &entry.primary_file.file_name,
            target_domain,
            is_liteloader,
        );
        let rel_path = format!("{}/{clean_name}", target_domain.as_dir_name());

        if entry.primary_file.blocked_distribution || entry.primary_file.download_url.is_none() {
            let old_match = if entry.dto.is_root {
                find_existing_project_match(entry.dto.platform, &entry.dto.project_id)
            } else {
                None
            };
            blocked_specs.push(BlockedFileSpec {
                key: format!("{}:{}", entry.dto.project_id, entry.dto.version_id),
                project_id: entry.dto.project_id.clone(),
                file_id: entry.dto.version_id.clone(),
                file_name: clean_name,
                upstream_file_name: entry.primary_file.file_name.clone(),
                expected_size: entry.primary_file.size_bytes.get(),
                expected_sha1: entry.primary_file.sha1.clone(),
                expected_md5: entry.primary_file.md5.clone(),
                murmur2: entry.primary_file.murmur2,
                download_page_url: entry
                    .dto
                    .website_url
                    .clone()
                    .unwrap_or_else(|| "https://www.curseforge.com/minecraft/mc-mods".to_string()),
                target_relative_path: rel_path,
                origin: "user".to_string(),
                target_enabled: old_match.as_ref().is_none_or(|(_, en)| *en),
                is_root: entry.dto.is_root,
                replace_old_relative_path: old_match.map(|(p, _)| p),
            });
        } else {
            to_download.push(entry);
        }
    }

    let total_units = (to_download.len() + blocked_specs.len()).max(1) as u64;
    if let Some(node) = task_node {
        node.add_total_units(total_units);
    }

    let job_id = Uuid::now_v7().to_string();
    let now = unix_timestamp_ms() as i64;
    db.create_install_job(&InstallJobRow {
        id: job_id.clone(),
        instance_id: Some(req.instance_id.clone()),
        job_kind: "install_batch_resources".to_string(),
        state: "running".to_string(),
        rollback_snapshot_id: None,
        payload_json: serde_json::to_string(req).unwrap_or_else(|_| "{}".to_string()),
        updated_at: now,
    })
    .await?;
    let job_guard = ActiveInstallJobGuard::new(db.clone(), job_id.clone());

    struct MaterializedItem {
        platform: PlatformSource,
        project_id: String,
        file_name: String,
        rel_path: String,
        blob: CasBlobRow,
        is_root: bool,
    }

    let work_res: AppResult<InstallPlatformResourceReportDto> = async {
        let mut materialized: Vec<MaterializedItem> = Vec::new();

        let download_results: Vec<AppResult<MaterializedItem>> = stream::iter(to_download)
            .map(|entry| {
                let db = db.clone();
                let paths = paths.clone();
                let net = net.clone();
                let jid = job_id.clone();
                async move {
                    if let Some(node) = task_node {
                        let label = entry.dto.zh_title.as_deref().unwrap_or(&entry.dto.title);
                        node.set_message(format!("正在下载 {label}..."));
                    }
                    let blob = download_and_ingest_platform_file(
                        &db,
                        &paths,
                        &net,
                        entry.dto.platform,
                        Some(&entry.dto.project_id),
                        Some(&entry.dto.version_id),
                        &entry.primary_file,
                        &[],
                        Some(&jid),
                        task_node.map(|n| (n, None)),
                    )
                    .await?;
                    if let Some(node) = task_node {
                        node.inc_completed_units();
                    }
                    let clean_name = sanitize_platform_filename_for_domain(
                        &entry.primary_file.file_name,
                        target_domain,
                        is_liteloader,
                    );
                    let rel_path = format!("{}/{clean_name}", target_domain.as_dir_name());
                    Ok(MaterializedItem {
                        platform: entry.dto.platform,
                        project_id: entry.dto.project_id,
                        file_name: clean_name,
                        rel_path,
                        blob,
                        is_root: entry.dto.is_root,
                    })
                }
            })
            .buffer_unordered(6)
            .collect()
            .await;

        for res in download_results {
            materialized.push(res?);
        }

        let mut blocked_session_id = None;
        let mut blocked_items = Vec::new();
        if !blocked_specs.is_empty() {
            let t12 = resolve_blocked_files_tier1_and_2(
                db,
                paths,
                net,
                blocked_specs,
                Some(&job_id),
                task_node,
            )
            .await?;
            for resolved in t12.resolved {
                if let Some(node) = task_node {
                    node.inc_completed_units();
                }
                materialized.push(MaterializedItem {
                    platform: PlatformSource::CurseForge,
                    project_id: resolved.spec.project_id.clone(),
                    file_name: resolved.spec.file_name.clone(),
                    rel_path: resolved.spec.target_relative_path.clone(),
                    blob: resolved.blob,
                    is_root: resolved.spec.is_root,
                });
            }
            if !t12.still_blocked.is_empty() {
                let cb = make_instance_capture_callback(
                    db.clone(),
                    paths.clone(),
                    instance_locks.clone(),
                    is_running_fn.clone(),
                    req.instance_id.clone(),
                    game_dir.to_path_buf(),
                    HashSet::new(),
                );
                let session = blocked_registry.start_session(
                    db.clone(),
                    paths.clone(),
                    Some(req.instance_id.clone()),
                    t12.still_blocked,
                    Vec::new(),
                    Some(cb),
                );
                blocked_session_id = Some(session.session_id);
                blocked_items = session.items;
                warnings.push("部分资源需要手动下载，已打开下载捕获窗口。".to_string());
            }
        }

        let mut installed_count = 0u32;
        let mut queued_for_exit = 0u32;
        let mut migrated_shader_config = false;
        let mut removed_old_paths: HashSet<String> = HashSet::new();
        let mut batch_add_specs: Vec<BatchAddBlobSpec> = Vec::with_capacity(materialized.len());
        let mut old_replacements: Vec<(String, String)> = Vec::new();

        for item in materialized {
            let old_match = if item.is_root {
                find_existing_project_match(item.platform, &item.project_id).or_else(|| {
                    let mid = item.blob.mod_id.as_deref()?;
                    existing_domain_rows
                        .iter()
                        .find(|r| {
                            !r.file.version_locked
                                && r.file.origin != "modpack"
                                && r.blob
                                    .mod_id
                                    .as_deref()
                                    .is_some_and(|m| m.eq_ignore_ascii_case(mid))
                        })
                        .map(|r| (r.file.relative_path.clone(), r.file.enabled))
                })
            } else {
                None
            };
            let target_enabled = old_match.as_ref().is_none_or(|(_, en)| *en);

            if is_running {
                let mutation = PendingMutation::AddBlob {
                    domain: target_domain,
                    file_name: item.file_name.clone(),
                    blob_sha256: item.blob.sha256.clone(),
                    force_copy: false,
                    origin: "user".to_string(),
                };
                let _ = core_storage::mutations::enqueue_mutation(db, &req.instance_id, &mutation)
                    .await?;
                if !target_enabled {
                    let disable_mut = PendingMutation::SetEnabled {
                        relative_path: item.rel_path.clone(),
                        enabled: false,
                    };
                    let _ = core_storage::mutations::enqueue_mutation(
                        db,
                        &req.instance_id,
                        &disable_mut,
                    )
                    .await?;
                }
                queued_for_exit += 1;
            } else {
                batch_add_specs.push(BatchAddBlobSpec {
                    domain: target_domain,
                    file_name: item.file_name.clone(),
                    blob_sha256: item.blob.sha256.clone(),
                    force_copy: false,
                    origin: "user".to_string(),
                    enabled: target_enabled,
                    version_locked_override: None,
                });
            }

            if let Some((old_rel, _)) = old_match
                && !old_rel.eq_ignore_ascii_case(&item.rel_path)
                && removed_old_paths.insert(old_rel.to_ascii_lowercase())
            {
                old_replacements.push((old_rel, item.rel_path));
            }
        }

        if !batch_add_specs.is_empty() {
            installed_count =
                apply_add_blobs_batch_now(db, paths, &req.instance_id, game_dir, &batch_add_specs)
                    .await?;
        }

        for (old_rel, new_rel) in old_replacements {
            if req.kind == ResourceKind::ShaderPack {
                let old_cfg = PathBuf::from(format!("{}.txt", game_dir.join(&old_rel).display()));
                let new_cfg = PathBuf::from(format!("{}.txt", game_dir.join(&new_rel).display()));
                if old_cfg.is_file() && !new_cfg.exists() {
                    if let Some(parent) = new_cfg.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    if let Err(err) = fs::copy(&old_cfg, &new_cfg) {
                        warn!(error = %err, "Failed migrating shader .zip.txt config");
                    } else {
                        migrated_shader_config = true;
                        info!(
                            from = %old_cfg.display(),
                            to = %new_cfg.display(),
                            "Migrated Iris/OptiFine shader config sidecar"
                        );
                    }
                }
            }
            let _ =
                remove_instance_file(db, paths, &req.instance_id, game_dir, &old_rel, is_running)
                    .await;
        }

        Ok(InstallPlatformResourceReportDto {
            installed_count,
            skipped_already_installed,
            queued_for_exit,
            migrated_shader_config,
            blocked_session_id,
            blocked_items,
            warnings,
        })
    }
    .await;

    match work_res {
        Ok(report) => {
            job_guard.complete().await?;
            Ok(report)
        }
        Err(err) => {
            let state = if matches!(err, AppError::Canceled) {
                "canceled"
            } else {
                "failed"
            };
            job_guard.fail(state, &err.to_string()).await;
            Err(err)
        }
    }
}
