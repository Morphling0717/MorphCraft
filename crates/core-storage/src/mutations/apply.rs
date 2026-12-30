use std::path::Path;

use core_db::{Database, FsFileCacheRow, InstanceFileRow};
use core_types::{AppError, AppResult, ResolvedAppPaths, unix_timestamp_ms};

use crate::cas::blob_path_for_sha256;
use crate::fs_fingerprint::stat_file_fingerprint;
use crate::linker::{
    atomic_rename_with_backoff, decouple_hardlink_to_writable_copy, materialize_blob_to_instance,
    unlink_cas_entry,
};
use crate::sync::{ContentDomain, disk_path_for_instance_file};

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
/// `version_locked` override (preserving prior `version_locked` when overwriting an existing row),
/// atomically cleaning `.disabled` siblings, resolving case-insensitive path collisions, and
/// updating `fs_file_cache` so subsequent `sync_instance_content` hits the 0ms fast-path.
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
    let relative_path = format!("{}/{file_name}", domain.as_dir_name());
    let blob_path = blob_path_for_sha256(&paths.store_dir, blob_sha256);
    if !blob_path.is_file() {
        return Err(AppError::Validation(format!(
            "找不到缓存文件 ({blob_sha256})"
        )));
    }

    let existing_rows = db.list_instance_files(instance_id).await?;
    let rel_lower = relative_path.to_ascii_lowercase();
    let mut inherited_locked = false;
    for old in &existing_rows {
        if old.relative_path.to_ascii_lowercase() == rel_lower {
            if old.version_locked {
                inherited_locked = true;
            }
            if old.relative_path != relative_path {
                let old_disk =
                    disk_path_for_instance_file(game_dir, &old.relative_path, old.enabled);
                let old_blob = blob_path_for_sha256(&paths.store_dir, &old.blob_sha256);
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = unlink_cas_entry(&old_disk, Some(&old_blob));
                })
                .await;
                let _ = db
                    .delete_instance_file(instance_id, &old.relative_path)
                    .await;
            }
        }
    }

    let sibling_disk = disk_path_for_instance_file(game_dir, &relative_path, !enabled);
    let dest_disk = disk_path_for_instance_file(game_dir, &relative_path, enabled);
    let blob_owned = blob_path.clone();
    let dest_owned = dest_disk.clone();
    let (link_mode, fp) = tokio::task::spawn_blocking(move || -> AppResult<_> {
        if sibling_disk.exists() {
            let _ = unlink_cas_entry(&sibling_disk, None);
        }
        let mode = materialize_blob_to_instance(&blob_owned, &dest_owned, force_copy)?;
        let fp = stat_file_fingerprint(&dest_owned)?;
        Ok((mode, fp))
    })
    .await
    .map_err(|e| AppError::Internal(format!("物化实例文件线程异常: {e}")))??;

    let now = unix_timestamp_ms() as i64;
    let effective_locked = version_locked_override.unwrap_or(inherited_locked);
    db.upsert_instance_file(&InstanceFileRow {
        instance_id: instance_id.to_string(),
        relative_path: relative_path.clone(),
        blob_sha256: blob_sha256.to_string(),
        link_mode: link_mode.as_str().to_string(),
        enabled,
        origin: origin.to_string(),
        version_locked: effective_locked,
        updated_at: now,
    })
    .await?;

    let disk_cache_key = if enabled {
        relative_path.clone()
    } else {
        format!("{relative_path}.disabled")
    };
    let opposite_cache_key = if enabled {
        format!("{relative_path}.disabled")
    } else {
        relative_path
    };
    let _ = db
        .delete_fs_cache_entry(instance_id, &opposite_cache_key)
        .await;
    db.upsert_fs_cache_entry(&FsFileCacheRow {
        instance_id: instance_id.to_string(),
        relative_path: disk_cache_key,
        dev_id: fp.dev_id as i64,
        ino: fp.ino as i64,
        file_size: fp.file_size as i64,
        mtime_ms: fp.mtime_ms,
        blob_sha256: Some(blob_sha256.to_string()),
        detected_ext: None,
        parse_error: None,
        updated_at: now,
    })
    .await?;

    Ok(())
}

pub(crate) async fn apply_set_enabled_now(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    existing: &InstanceFileRow,
    enabled: bool,
) -> AppResult<()> {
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
    let to_stat = to_disk.clone();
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

    Ok(())
}

pub(crate) async fn apply_remove_file_now(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    existing: &InstanceFileRow,
) -> AppResult<()> {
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
    Ok(())
}

pub(crate) async fn apply_decouple_now(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    existing: &InstanceFileRow,
) -> AppResult<()> {
    let disk_path =
        disk_path_for_instance_file(game_dir, &existing.relative_path, existing.enabled);
    let blob_path = blob_path_for_sha256(&paths.store_dir, &existing.blob_sha256);
    if !blob_path.is_file() {
        return Err(AppError::Validation(format!(
            "找不到缓存文件 ({})",
            existing.blob_sha256
        )));
    }

    let disk_c = disk_path.clone();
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

    Ok(())
}
