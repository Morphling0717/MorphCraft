mod cas_ingest;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_db::{CasBlobRow, Database, InstallJobRow};
use core_net::NetClient;
use core_storage::{
    BatchAddBlobSpec, ContentDomain, PendingMutation, apply_add_blobs_batch_now,
    normalize_mod_filename, remove_instance_file, strip_disabled_suffix,
};
use core_types::{
    AppError, AppResult, InstanceLockManager, ResolvedAppPaths, TaskNode, unix_timestamp_ms,
};
use futures_util::stream::{self, StreamExt};
use tracing::{info, warn};
use uuid::Uuid;

pub(crate) use self::cas_ingest::ActiveInstallJobGuard;
pub use self::cas_ingest::download_and_ingest_platform_file;
use crate::blocked_watcher::{
    BlockedDownloadRegistry, BlockedFileSpec, make_instance_capture_callback,
    resolve_blocked_files_tier1_and_2,
};
use crate::models::{InstallPlatformResourceReportDto, InstallPlatformResourceReq, ResourceKind};
use crate::modpack::archive_guard::sanitize_archive_rel_path;
use crate::resolver::{ResolvedDownloadEntry, resolve_resource_install_plan};

/// Validates an optional `replace_existing_relative_path` against archive path traversal and
/// ensures it stays strictly inside the target `ContentDomain` directory.
/// Strips any trailing `.disabled` suffix so disabled mods/packs can be upgraded cleanly.
fn validate_replace_relative_path(raw: &str, target_domain: ContentDomain) -> AppResult<String> {
    let (stripped, _) = strip_disabled_suffix(raw.trim());
    let clean = sanitize_archive_rel_path(stripped)?;
    let expected_prefix = format!("{}/", target_domain.as_dir_name());
    let Some(rest) = clean.strip_prefix(&expected_prefix) else {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: format!("替换路径必须位于 {expected_prefix} 域目录内，已阻断越界删除"),
        });
    };
    if rest.is_empty() || rest.contains('/') {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: "替换路径必须指向域根目录下的单个资源文件".to_string(),
        });
    }
    Ok(clean)
}

/// Installs a platform resource (plus its missing `Required` dependencies) into a target instance,
/// preserving `.zip` extensions for ResourcePacks/ShaderPacks, pinning in-flight CAS blobs against
/// concurrent GC, supporting running-game deferred mutations, CurseForge 4-tier blocked-file
/// resolution, automatic same-project version replacement, and shader `.zip.txt` migration.
#[allow(clippy::too_many_arguments)]
pub async fn install_platform_resource(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    blocked_registry: &BlockedDownloadRegistry,
    instance_locks: &InstanceLockManager,
    is_running_fn: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    curseforge_api_key: Option<String>,
    req: &InstallPlatformResourceReq,
    game_dir: &Path,
    is_running: bool,
    task_node: Option<&TaskNode>,
) -> AppResult<InstallPlatformResourceReportDto> {
    let target_domain = req
        .kind
        .content_domain()
        .ok_or_else(|| AppError::Validation("整合包请使用整合包部署接口安装".to_string()))?;

    let validated_explicit_replace = match req
        .replace_existing_relative_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(validate_replace_relative_path(raw, target_domain)?),
        None => None,
    };

    let inst = db
        .get_instance(&req.instance_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未找到目标实例 ({})", req.instance_id)))?;
    let is_liteloader = inst.primary_loader.eq_ignore_ascii_case("liteloader");

    let graph = resolve_resource_install_plan(
        db,
        net,
        curseforge_api_key,
        &req.instance_id,
        req.platform,
        req.kind,
        &req.project_id,
        &req.version_id,
        req.include_dependencies,
    )
    .await?;

    let existing_domain_rows = db
        .list_instance_files_with_blobs(&req.instance_id, Some(target_domain.as_dir_name()))
        .await?;
    let auto_project_replace = if validated_explicit_replace.is_none() {
        existing_domain_rows
            .iter()
            .find(|r| {
                !r.file.version_locked
                    && r.file.origin != "modpack"
                    && r.blob
                        .upstream_source
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(req.platform.as_str()))
                    && r.blob.upstream_project_id.as_deref() == Some(req.project_id.as_str())
            })
            .map(|r| r.file.relative_path.clone())
    } else {
        None
    };

    let known_replace_rel = validated_explicit_replace
        .clone()
        .or_else(|| auto_project_replace.clone());
    let known_replace_enabled = known_replace_rel
        .as_deref()
        .and_then(|rel| {
            existing_domain_rows
                .iter()
                .find(|r| r.file.relative_path.eq_ignore_ascii_case(rel))
                .map(|r| r.file.enabled)
        })
        .unwrap_or(true);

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
            let replace_old = if entry.dto.is_root {
                known_replace_rel.clone()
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
                target_enabled: if entry.dto.is_root {
                    known_replace_enabled
                } else {
                    true
                },
                is_root: entry.dto.is_root,
                replace_old_relative_path: replace_old,
            });
        } else {
            to_download.push(entry);
        }
    }

    let job_id = Uuid::now_v7().to_string();
    let now = unix_timestamp_ms() as i64;
    db.create_install_job(&InstallJobRow {
        id: job_id.clone(),
        instance_id: Some(req.instance_id.clone()),
        job_kind: "install_resource".to_string(),
        state: "running".to_string(),
        rollback_snapshot_id: None,
        payload_json: serde_json::to_string(req).unwrap_or_else(|_| "{}".to_string()),
        updated_at: now,
    })
    .await?;
    let job_guard = ActiveInstallJobGuard::new(db.clone(), job_id.clone());

    let work_res: AppResult<InstallPlatformResourceReportDto> = async {
        let mut materialized_blobs: Vec<(String, String, CasBlobRow, bool)> = Vec::new();

        let download_results: Vec<AppResult<(String, String, CasBlobRow, bool)>> =
            stream::iter(to_download)
                .map(|entry| {
                    let db = db.clone();
                    let paths = paths.clone();
                    let net = net.clone();
                    let jid = job_id.clone();
                    async move {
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
                        let clean_name = sanitize_platform_filename_for_domain(
                            &entry.primary_file.file_name,
                            target_domain,
                            is_liteloader,
                        );
                        let rel = format!("{}/{clean_name}", target_domain.as_dir_name());
                        Ok((clean_name, rel, blob, entry.dto.is_root))
                    }
                })
                .buffer_unordered(4)
                .collect()
                .await;

        for res in download_results {
            materialized_blobs.push(res?);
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
                let clean_name = resolved.spec.file_name.clone();
                let rel = resolved.spec.target_relative_path.clone();
                materialized_blobs.push((clean_name, rel, resolved.blob, resolved.spec.is_root));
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
                warnings.push(
                    "部分 CurseForge 资源禁用了三方 API 自动下载，已弹出自动捕获向导。".to_string(),
                );
            }
        }

        let new_root_mod_id = materialized_blobs
            .iter()
            .find(|(_, _, _, is_root)| *is_root)
            .and_then(|(_, _, blob, _)| blob.mod_id.clone());
        let effective_replace_old =
            validated_explicit_replace
                .or(auto_project_replace)
                .or_else(|| {
                    let root_mid = new_root_mod_id.as_deref()?;
                    existing_domain_rows
                        .iter()
                        .find(|r| {
                            !r.file.version_locked
                                && r.file.origin != "modpack"
                                && r.blob
                                    .mod_id
                                    .as_deref()
                                    .is_some_and(|m| m.eq_ignore_ascii_case(root_mid))
                        })
                        .map(|r| r.file.relative_path.clone())
                });
        let inherited_root_enabled = effective_replace_old
            .as_deref()
            .and_then(|rel| {
                existing_domain_rows
                    .iter()
                    .find(|r| r.file.relative_path.eq_ignore_ascii_case(rel))
                    .map(|r| r.file.enabled)
            })
            .unwrap_or(true);

        let mut installed_count = 0u32;
        let mut queued_for_exit = 0u32;
        let mut migrated_shader_config = false;
        let mut new_root_filename: Option<String> = None;
        let mut batch_add_specs: Vec<BatchAddBlobSpec> =
            Vec::with_capacity(materialized_blobs.len());

        for (file_name, rel_path, blob, is_root) in materialized_blobs {
            if is_root {
                new_root_filename = Some(file_name.clone());
            }
            let target_enabled = if is_root {
                inherited_root_enabled
            } else {
                true
            };
            if is_running {
                let mutation = PendingMutation::AddBlob {
                    domain: target_domain,
                    file_name,
                    blob_sha256: blob.sha256.clone(),
                    force_copy: false,
                    origin: "user".to_string(),
                };
                let _ = core_storage::mutations::enqueue_mutation(db, &req.instance_id, &mutation)
                    .await?;
                if !target_enabled {
                    let disable_mut = PendingMutation::SetEnabled {
                        relative_path: rel_path,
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
                    file_name,
                    blob_sha256: blob.sha256,
                    force_copy: false,
                    origin: "user".to_string(),
                    enabled: target_enabled,
                    version_locked_override: None,
                });
            }
        }

        if !batch_add_specs.is_empty() {
            installed_count =
                apply_add_blobs_batch_now(db, paths, &req.instance_id, game_dir, &batch_add_specs)
                    .await?;
        }

        if let Some(old_rel) = effective_replace_old.as_deref()
            && let Some(new_name) = new_root_filename.as_deref()
        {
            let new_rel = format!("{}/{new_name}", target_domain.as_dir_name());
            if !old_rel.eq_ignore_ascii_case(&new_rel) {
                if req.kind == ResourceKind::ShaderPack {
                    let old_disk = game_dir.join(old_rel);
                    let old_cfg = PathBuf::from(format!("{}.txt", old_disk.display()));
                    let new_cfg =
                        PathBuf::from(format!("{}.txt", game_dir.join(&new_rel).display()));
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
                let _ = remove_instance_file(
                    db,
                    paths,
                    &req.instance_id,
                    game_dir,
                    old_rel,
                    is_running,
                )
                .await;
            }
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

/// Domain-aware platform filename sanitizer:
/// - `Mods`: repairs malformed suffixes (`.JAR` -> `.jar`, `.jar.zip` -> `.jar`) while preserving `.litemod` for LiteLoader;
/// - `ResourcePacks` / `ShaderPacks`: strictly preserves `.zip` (NEVER rewrites them to `.jar`!).
pub fn sanitize_platform_filename_for_domain(
    raw: &str,
    domain: ContentDomain,
    is_liteloader: bool,
) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let cleaned: String = base
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || (c as u32) < 0x20
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_end_matches([' ', '.']).trim();

    let default_ext = match domain {
        ContentDomain::Mods => "jar",
        ContentDomain::ResourcePacks | ContentDomain::ShaderPacks => "zip",
    };

    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return format!("resource_{}.{default_ext}", Uuid::now_v7().simple());
    }

    let normalized = match domain {
        ContentDomain::Mods => normalize_mod_filename(trimmed, is_liteloader),
        ContentDomain::ResourcePacks | ContentDomain::ShaderPacks => {
            let lower = trimmed.to_ascii_lowercase();
            if lower.ends_with(".zip") {
                format!("{}.zip", &trimmed[..trimmed.len() - 4])
            } else {
                format!("{trimmed}.zip")
            }
        }
    };

    if normalized.is_empty() || normalized == "." || normalized == ".." {
        format!("resource_{}.{default_ext}", Uuid::now_v7().simple())
    } else if sanitize_archive_rel_path(&normalized).is_err() {
        format!("pack_{normalized}")
    } else {
        normalized
    }
}

/// Backward-compatible wrapper sanitizing a Mod filename.
pub fn sanitize_platform_filename(raw: &str) -> String {
    sanitize_platform_filename_for_domain(raw, ContentDomain::Mods, false)
}
