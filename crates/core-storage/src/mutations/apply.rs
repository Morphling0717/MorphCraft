use std::collections::HashMap;
use std::path::{Path, PathBuf};

use core_db::{Database, FsFileCacheRow, InstanceFileRow};
use core_types::{AppError, AppResult, ResolvedAppPaths, unix_timestamp_ms};

use crate::cas::blob_path_for_sha256;
use crate::fs_fingerprint::stat_file_fingerprint;
use crate::linker::{
    LinkMode, atomic_rename_with_backoff, decouple_hardlink_to_writable_copy,
    materialize_blob_to_instance, unlink_cas_entry,
};
use crate::sync::{ContentDomain, disk_path_for_instance_file, invalidate_synced_dir_fingerprint};

#[derive(Debug, Clone)]
pub struct BatchAddBlobSpec {
    pub domain: ContentDomain,
    pub file_name: String,
    pub blob_sha256: String,
    pub force_copy: bool,
    pub origin: String,
    pub enabled: bool,
    pub version_locked_override: Option<bool>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn apply_add_blob_now(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    domain: ContentDomain,
    file_name: &str,
    blob_sha256: &str,
    force_copy: bool,
    origin: &str,
) -> AppResult<()> {
    apply_add_blob_with_state_now(
        db,
        paths,
        instance_id,
        game_dir,
        domain,
        file_name,
        blob_sha256,
        force_copy,
        origin,
        true,
        None,
    )
    .await
}

/// Materializes a CAS blob into an instance with explicit `enabled` state and optional
/// `version_locked` override (preserving prior `version_locked` when overwriting an existing row).
#[allow(clippy::too_many_arguments)]
pub async fn apply_add_blob_with_state_now(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    domain: ContentDomain,
    file_name: &str,
    blob_sha256: &str,
    force_copy: bool,
    origin: &str,
    enabled: bool,
    version_locked_override: Option<bool>,
) -> AppResult<()> {
    let spec = BatchAddBlobSpec {
        domain,
        file_name: file_name.to_string(),
        blob_sha256: blob_sha256.to_string(),
        force_copy,
        origin: origin.to_string(),
        enabled,
        version_locked_override,
    };
    let _ = apply_add_blobs_batch_now(db, paths, instance_id, game_dir, &[spec]).await?;
    Ok(())
}

/// Materializes `1..=N` CAS blobs into an instance in ONE `list_instance_files` query, ONE
/// `spawn_blocking` disk pass, and ONE atomic SQLite `BEGIN IMMEDIATE` transaction (eliminating
/// the `O(N²)` table-read amplification and `3×N` transaction storm during modpack installs).
pub async fn apply_add_blobs_batch_now(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    specs: &[BatchAddBlobSpec],
) -> AppResult<u32> {
    if specs.is_empty() {
        return Ok(0);
    }
    invalidate_synced_dir_fingerprint(instance_id);

    // Deduplicate specs by case-insensitive target relative_path (last writer wins)
    let mut deduped: Vec<BatchAddBlobSpec> = Vec::with_capacity(specs.len());
    let mut index_by_lower: HashMap<String, usize> = HashMap::with_capacity(specs.len());
    for s in specs {
        let rel_lower = format!("{}/{}", s.domain.as_dir_name(), s.file_name).to_ascii_lowercase();
        if let Some(&idx) = index_by_lower.get(&rel_lower) {
            deduped[idx] = s.clone();
        } else {
            index_by_lower.insert(rel_lower, deduped.len());
            deduped.push(s.clone());
        }
    }

    let existing_rows = db.list_instance_files(instance_id).await?;
    let mut existing_by_lower: HashMap<String, Vec<InstanceFileRow>> = HashMap::new();
    for old in existing_rows {
        existing_by_lower
            .entry(old.relative_path.to_ascii_lowercase())
            .or_default()
            .push(old);
    }

    struct DiskWorkItem {
        spec: BatchAddBlobSpec,
        relative_path: String,
        blob_path: PathBuf,
        dest_disk: PathBuf,
        sibling_disk: PathBuf,
        case_collisions_to_unlink: Vec<(PathBuf, PathBuf, String)>,
        inherited_locked: bool,
    }

    let mut work_items = Vec::with_capacity(deduped.len());
    for spec in deduped {
        let relative_path = format!("{}/{}", spec.domain.as_dir_name(), spec.file_name);
        let blob_path = blob_path_for_sha256(&paths.store_dir, &spec.blob_sha256);
        let rel_lower = relative_path.to_ascii_lowercase();
        let mut inherited_locked = false;
        let mut collisions = Vec::new();
        if let Some(olds) = existing_by_lower.get(&rel_lower) {
            for old in olds {
                if old.version_locked {
                    inherited_locked = true;
                }
                if old.relative_path != relative_path {
                    let old_disk =
                        disk_path_for_instance_file(game_dir, &old.relative_path, old.enabled);
                    let old_blob = blob_path_for_sha256(&paths.store_dir, &old.blob_sha256);
                    collisions.push((old_disk, old_blob, old.relative_path.clone()));
                }
            }
        }
        let sibling_disk = disk_path_for_instance_file(game_dir, &relative_path, !spec.enabled);
        let dest_disk = disk_path_for_instance_file(game_dir, &relative_path, spec.enabled);
        work_items.push(DiskWorkItem {
            spec,
            relative_path,
            blob_path,
            dest_disk,
            sibling_disk,
            case_collisions_to_unlink: collisions,
            inherited_locked,
        });
    }

    let inst_id_owned = instance_id.to_string();
    let (file_upserts, cache_upserts, deleted_files, deleted_caches) =
        tokio::task::spawn_blocking(move || -> AppResult<_> {
            let now = unix_timestamp_ms() as i64;
            let mut file_upserts = Vec::with_capacity(work_items.len());
            let mut cache_upserts = Vec::with_capacity(work_items.len());
            let mut deleted_files = Vec::new();
            let mut deleted_caches = Vec::with_capacity(work_items.len());

            for item in work_items {
                if !item.blob_path.is_file() {
                    return Err(AppError::Validation(format!(
                        "找不到缓存文件 ({})",
                        item.spec.blob_sha256
                    )));
                }
                for (old_disk, old_blob, old_rel) in item.case_collisions_to_unlink {
                    let _ = unlink_cas_entry(&old_disk, Some(&old_blob));
                    deleted_caches.push(old_rel.clone());
                    deleted_caches.push(format!("{old_rel}.disabled"));
                    deleted_files.push(old_rel);
                }
                if item.sibling_disk.exists() {
                    let _ = unlink_cas_entry(&item.sibling_disk, None);
                }
                let link_mode: LinkMode = materialize_blob_to_instance(
                    &item.blob_path,
                    &item.dest_disk,
                    item.spec.force_copy,
                )?;
                let fp = stat_file_fingerprint(&item.dest_disk)?;

                let effective_locked = item
                    .spec
                    .version_locked_override
                    .unwrap_or(item.inherited_locked);
                file_upserts.push(InstanceFileRow {
                    instance_id: inst_id_owned.clone(),
                    relative_path: item.relative_path.clone(),
                    blob_sha256: item.spec.blob_sha256.clone(),
                    link_mode: link_mode.as_str().to_string(),
                    enabled: item.spec.enabled,
                    origin: item.spec.origin,
                    version_locked: effective_locked,
                    updated_at: now,
                });

                let (disk_cache_key, opposite_cache_key) = if item.spec.enabled {
                    (
                        item.relative_path.clone(),
                        format!("{}.disabled", item.relative_path),
                    )
                } else {
                    (
                        format!("{}.disabled", item.relative_path),
                        item.relative_path,
                    )
                };
                deleted_caches.push(opposite_cache_key);
                cache_upserts.push(FsFileCacheRow {
                    instance_id: inst_id_owned.clone(),
                    relative_path: disk_cache_key,
                    dev_id: fp.dev_id as i64,
                    ino: fp.ino as i64,
                    file_size: fp.file_size as i64,
                    mtime_ms: fp.mtime_ms,
                    blob_sha256: Some(item.spec.blob_sha256),
                    detected_ext: None,
                    parse_error: None,
                    updated_at: now,
                });
            }
            Ok((file_upserts, cache_upserts, deleted_files, deleted_caches))
        })
        .await
        .map_err(|e| AppError::Internal(format!("批量物化实例文件线程异常: {e}")))??;

    let clear_peer_sync = file_upserts.iter().any(|r| r.origin != "p2p_sync");
    let count = file_upserts.len() as u32;
    db.commit_instance_files_and_cache_batch(
        instance_id,
        &file_upserts,
        &cache_upserts,
        &deleted_files,
        &deleted_caches,
        clear_peer_sync,
    )
    .await?;
    invalidate_synced_dir_fingerprint(instance_id);
    Ok(count)
}

pub(crate) async fn apply_set_enabled_now(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    existing: &InstanceFileRow,
    enabled: bool,
) -> AppResult<()> {
    invalidate_synced_dir_fingerprint(instance_id);
    let from_disk =
        disk_path_for_instance_file(game_dir, &existing.relative_path, existing.enabled);
    let to_disk = disk_path_for_instance_file(game_dir, &existing.relative_path, enabled);
    let blob_path = blob_path_for_sha256(&paths.store_dir, &existing.blob_sha256);

    if from_disk != to_disk {
        let from_c = from_disk.clone();
        let to_c = to_disk.clone();
        let blob_c = blob_path.clone();
        let force_copy = existing.link_mode.eq_ignore_ascii_case("copy");
        tokio::task::spawn_blocking(move || -> AppResult<()> {
            if from_c.exists() {
                if to_c.exists() {
                    unlink_cas_entry(&to_c, Some(&blob_c))?;
                }
                atomic_rename_with_backoff(&from_c, &to_c)?;
            } else if !to_c.exists() && blob_c.is_file() {
                let _ = materialize_blob_to_instance(&blob_c, &to_c, force_copy)?;
            }
            Ok(())
        })
        .await
        .map_err(|e| AppError::Internal(format!("启停重命名线程异常: {e}")))??;
    }

    let now = unix_timestamp_ms() as i64;
    db.set_instance_file_enabled(instance_id, &existing.relative_path, enabled, now)
        .await?;

    let old_cache_key = if existing.enabled {
        existing.relative_path.clone()
    } else {
        format!("{}.disabled", existing.relative_path)
    };
    let new_cache_key = if enabled {
        existing.relative_path.clone()
    } else {
        format!("{}.disabled", existing.relative_path)
    };
    if old_cache_key != new_cache_key {
        let _ = db.delete_fs_cache_entry(instance_id, &old_cache_key).await;
    }
    let to_stat = to_disk;
    if let Ok(Ok(fp)) = tokio::task::spawn_blocking(move || stat_file_fingerprint(&to_stat)).await {
        let _ = db
            .upsert_fs_cache_entry(&FsFileCacheRow {
                instance_id: instance_id.to_string(),
                relative_path: new_cache_key,
                dev_id: fp.dev_id as i64,
                ino: fp.ino as i64,
                file_size: fp.file_size as i64,
                mtime_ms: fp.mtime_ms,
                blob_sha256: Some(existing.blob_sha256.clone()),
                detected_ext: None,
                parse_error: None,
                updated_at: now,
            })
            .await;
    }
    invalidate_synced_dir_fingerprint(instance_id);
    Ok(())
}

pub(crate) async fn apply_remove_file_now(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    existing: &InstanceFileRow,
) -> AppResult<()> {
    invalidate_synced_dir_fingerprint(instance_id);
    let disk_enabled = disk_path_for_instance_file(game_dir, &existing.relative_path, true);
    let disk_disabled = disk_path_for_instance_file(game_dir, &existing.relative_path, false);
    let blob_path = blob_path_for_sha256(&paths.store_dir, &existing.blob_sha256);

    tokio::task::spawn_blocking(move || -> AppResult<()> {
        if disk_enabled.exists() {
            unlink_cas_entry(&disk_enabled, Some(&blob_path))?;
        }
        if disk_disabled.exists() {
            unlink_cas_entry(&disk_disabled, Some(&blob_path))?;
        }
        Ok(())
    })
    .await
    .map_err(|e| AppError::Internal(format!("移除实例文件线程异常: {e}")))??;

    db.delete_instance_file(instance_id, &existing.relative_path)
        .await?;
    let _ = db
        .delete_fs_cache_entry(instance_id, &existing.relative_path)
        .await;
    let _ = db
        .delete_fs_cache_entry(instance_id, &format!("{}.disabled", existing.relative_path))
        .await;
    invalidate_synced_dir_fingerprint(instance_id);
    Ok(())
}

pub(crate) async fn apply_decouple_now(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    existing: &InstanceFileRow,
) -> AppResult<()> {
    invalidate_synced_dir_fingerprint(instance_id);
    let disk_path =
        disk_path_for_instance_file(game_dir, &existing.relative_path, existing.enabled);
    let blob_path = blob_path_for_sha256(&paths.store_dir, &existing.blob_sha256);
    if !blob_path.is_file() {
        return Err(AppError::Validation(format!(
            "找不到缓存文件 ({})",
            existing.blob_sha256
        )));
    }

    let disk_c = disk_path;
    let fp = tokio::task::spawn_blocking(move || -> AppResult<_> {
        decouple_hardlink_to_writable_copy(&blob_path, &disk_c)?;
        stat_file_fingerprint(&disk_c)
    })
    .await
    .map_err(|e| AppError::Internal(format!("解耦复制线程异常: {e}")))??;

    let now = unix_timestamp_ms() as i64;
    db.set_instance_file_link_mode(instance_id, &existing.relative_path, "copy", now)
        .await?;
    let cache_key = if existing.enabled {
        existing.relative_path.clone()
    } else {
        format!("{}.disabled", existing.relative_path)
    };
    let _ = db
        .upsert_fs_cache_entry(&FsFileCacheRow {
            instance_id: instance_id.to_string(),
            relative_path: cache_key,
            dev_id: fp.dev_id as i64,
            ino: fp.ino as i64,
            file_size: fp.file_size as i64,
            mtime_ms: fp.mtime_ms,
            blob_sha256: Some(existing.blob_sha256.clone()),
            detected_ext: None,
            parse_error: None,
            updated_at: now,
        })
        .await;
    invalidate_synced_dir_fingerprint(instance_id);
    Ok(())
}
