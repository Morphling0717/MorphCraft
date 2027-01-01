use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use core_db::{Database, FsFileCacheRow, InstanceComponentRow, InstanceFileRow, InstanceRow};
use core_types::{AppError, AppResult, ResolvedAppPaths, unix_timestamp_ms};
use tracing::info;

use crate::cas::blob_path_for_sha256;
use crate::fs_fingerprint::stat_file_fingerprint;
use crate::linker::{
    LinkMode, materialize_blob_to_instance, remove_dir_all_preserving_cas_readonly,
    rename_preserving_case_only_change, unlink_cas_entry,
};
use crate::parsers::sniffer::strip_disabled_suffix;
use crate::sync::{
    ContentDomain, disk_path_for_instance_file, invalidate_synced_dir_fingerprint,
    is_managed_filename,
};

use super::config_archive::{
    commit_staged_config_dirs_atomically, stage_config_archive_for_rollback,
};
use super::{
    RollbackReportDto, SnapshotComponentEntry, SnapshotFileEntry, SnapshotManifestV1,
    create_instance_snapshot_with_protection, remember_app_paths, resolve_snapshot_archive_path,
};

/// Rolls an instance back to `snapshot_id` with full safety guarantees:
/// 1. Refuses rollback while the game is running (`AppError::InstanceBusy`);
/// 2. Pre-verifies every referenced CAS blob and resolved config archive exist before touching disk;
/// 3. Pre-extracts `<snap_id>_config.tar.zst` into staging and automatically captures
///    `[自动保护] 回滚前状态备份` first;
/// 4. Atomically swaps allowlisted `config/` directories BEFORE touching `mods/`, `resourcepacks/`,
///    or `shaderpacks/` so a Windows directory lock on `config/` fails early without leaving
///    managed content out of sync with SQLite;
/// 5. Incrementally reconciles managed dirs via `(dev_id, ino)` fast-skip and commits SQLite
///    (including `peer_sync_fingerprint` restoration);
/// 6. PHYSICALLY NEVER touches `saves/`, `screenshots/`, `journeymap/`, `xaero*`, `options.txt`,
///    or `servers.dat`.
pub async fn rollback_instance_snapshot(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance: &InstanceRow,
    game_dir: &Path,
    snapshot_id: &str,
    is_running: bool,
) -> AppResult<RollbackReportDto> {
    remember_app_paths(&instance.id, paths);

    if is_running {
        return Err(AppError::InstanceBusy {
            instance_id: instance.id.clone(),
            reason: "游戏运行中，请先关闭游戏再恢复备份".to_string(),
        });
    }

    let snap_row = db
        .get_instance_snapshot(&instance.id, snapshot_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未找到备份: {snapshot_id}")))?;

    let manifest: SnapshotManifestV1 = serde_json::from_str(&snap_row.manifest_json)
        .map_err(|e| AppError::Validation(format!("快照清单已损坏: {e}")))?;

    let resolved_config_archive = snap_row
        .config_archive_path
        .as_deref()
        .map(|stored| resolve_snapshot_archive_path(paths, &instance.id, stored));

    let store_dir = paths.store_dir.clone();
    let required_blobs: Vec<String> = manifest
        .files
        .iter()
        .map(|f| f.blob_sha256.clone())
        .collect();
    let expected_config_archive = resolved_config_archive.clone();
    tokio::task::spawn_blocking(move || -> AppResult<()> {
        for sha in required_blobs {
            let p = blob_path_for_sha256(&store_dir, &sha);
            if !p.is_file() {
                return Err(AppError::Validation(format!(
                    "恢复失败：缺少缓存文件 ({sha})，未修改任何内容"
                )));
            }
        }
        if let Some(cfg_path) = expected_config_archive.as_deref()
            && !cfg_path.is_file()
        {
            return Err(AppError::Validation(format!(
                "回滚中止：快照关联的配置归档文件缺失 ({})，未对当前实例做任何修改",
                cfg_path.display()
            )));
        }
        Ok(())
    })
    .await
    .map_err(|e| AppError::Internal(format!("回滚校验线程异常: {e}")))??;

    let fresh_inst = db
        .get_instance(&instance.id)
        .await?
        .unwrap_or_else(|| instance.clone());

    let current_components = db.list_instance_components(&fresh_inst.id).await?;
    let restored_components: Option<Vec<InstanceComponentRow>> =
        if !manifest.components.is_empty() && !manifest.mc_version.is_empty() {
            Some(
                manifest
                    .components
                    .iter()
                    .map(|c| snapshot_component_to_row(&fresh_inst.id, c))
                    .collect(),
            )
        } else {
            None
        };

    let components_changed = restored_components.as_ref().is_some_and(|target| {
        let cur_sig: Vec<(&str, &str, bool, Option<&str>)> = current_components
            .iter()
            .map(|c| {
                (
                    c.component_uid.as_str(),
                    c.version.as_str(),
                    c.enabled,
                    c.custom_patch_json.as_deref(),
                )
            })
            .collect();
        let target_sig: Vec<(&str, &str, bool, Option<&str>)> = target
            .iter()
            .map(|c| {
                (
                    c.component_uid.as_str(),
                    c.version.as_str(),
                    c.enabled,
                    c.custom_patch_json.as_deref(),
                )
            })
            .collect();
        cur_sig != target_sig || fresh_inst.mc_version != manifest.mc_version
    });

    let component_drift_warning = if components_changed {
        Some(format!(
            "已同步恢复备份记录的版本组件（MC {} / {}），下次启动将自动校验运行库。",
            manifest.mc_version, manifest.primary_loader
        ))
    } else if manifest.config_skipped_files > 0 {
        Some(format!(
            "该备份创建时跳过了 {} 个过大或被占用的配置文件。",
            manifest.config_skipped_files
        ))
    } else {
        None
    };

    // 1. Pre-extract and verify `<snap_id>_config.tar.zst` into staging BEFORE mutating any live files
    let archive_opt = resolved_config_archive;
    let game_dir_stage = game_dir.to_path_buf();
    let staging_dir_opt = tokio::task::spawn_blocking(move || {
        stage_config_archive_for_rollback(archive_opt.as_deref(), &game_dir_stage)
    })
    .await
    .map_err(|e| AppError::Internal(format!("配置暂存解压线程异常: {e}")))??;

    struct StagingCleanupGuard(Option<PathBuf>);
    impl Drop for StagingCleanupGuard {
        fn drop(&mut self) {
            if let Some(dir) = self.0.take() {
                let _ = remove_dir_all_preserving_cas_readonly(&dir);
            }
        }
    }
    let mut staging_guard = StagingCleanupGuard(staging_dir_opt);

    // 2. Auto-backup current state BEFORE rolling back, protecting `snapshot_id` from auto-pruning
    let backup_snap = create_instance_snapshot_with_protection(
        db,
        paths,
        &fresh_inst,
        game_dir,
        "[自动保护] 回滚前状态备份",
        false,
        Some(snapshot_id),
    )
    .await?;

    // 3. Atomically swap staged allowlisted config dirs FIRST (`config/`, `defaultconfigs/`, `kubejs/`)
    // so a locked `config/` directory on Windows aborts early before `mods/` is touched!
    let game_dir_cfg = game_dir.to_path_buf();
    let dirs_included = manifest.config_dirs_included.clone();
    let staged_for_swap = staging_guard.0.take();
    let config_restored = tokio::task::spawn_blocking(move || {
        commit_staged_config_dirs_atomically(
            staged_for_swap.as_deref(),
            &game_dir_cfg,
            &dirs_included,
        )
    })
    .await
    .map_err(|e| AppError::Internal(format!("配置原子回滚线程异常: {e}")))??;

    // 4. Incrementally reconcile managed content dirs (`mods/`, `resourcepacks/`, `shaderpacks/`)
    let store_dir = paths.store_dir.clone();
    let game_dir_c = game_dir.to_path_buf();
    let manifest_files = manifest.files.clone();
    let inst_id = fresh_inst.id.clone();

    let (reconcile_stats, new_db_rows, new_cache_rows) = tokio::task::spawn_blocking(move || {
        reconcile_managed_dirs_to_snapshot(&store_dir, &game_dir_c, &inst_id, &manifest_files)
    })
    .await
    .map_err(|e| AppError::Internal(format!("回滚文件对账线程异常: {e}")))??;

    // 5. Commit all SQLite tables atomically in ONE `BEGIN IMMEDIATE` transaction (including peer_sync_fingerprint)
    let modpack_restore = manifest.captures_modpack_state.then_some((
        manifest.modpack_meta_json.as_deref(),
        manifest.override_baselines.as_slice(),
    ));
    let comp_restore = restored_components
        .as_deref()
        .map(|comps| (manifest.mc_version.as_str(), comps, components_changed));
    let peer_sync_restore = Some(if manifest.captures_peer_sync_state {
        manifest.peer_sync_fingerprint.as_deref()
    } else {
        None
    });

    db.commit_snapshot_rollback_state_with_peer_sync(
        &fresh_inst.id,
        &new_db_rows,
        &new_cache_rows,
        modpack_restore,
        comp_restore,
        peer_sync_restore,
    )
    .await?;
    invalidate_synced_dir_fingerprint(&fresh_inst.id);

    if components_changed {
        let lock_file = paths
            .instances_dir
            .join(&fresh_inst.id)
            .join(".install-lock.json");
        let _ = fs::remove_file(&lock_file);
    }

    info!(
        instance_id = %instance.id,
        target_snapshot = %snapshot_id,
        pre_backup = %backup_snap.id,
        preserved = reconcile_stats.preserved,
        restored = reconcile_stats.restored,
        removed = reconcile_stats.removed,
        toggled = reconcile_stats.toggled,
        config_restored,
        "Instance Time Machine rollback completed safely"
    );

    Ok(RollbackReportDto {
        target_snapshot_id: snapshot_id.to_string(),
        pre_rollback_backup_id: backup_snap.id,
        preserved_files: reconcile_stats.preserved,
        restored_files: reconcile_stats.restored,
        removed_files: reconcile_stats.removed,
        toggled_files: reconcile_stats.toggled,
        config_restored,
        saves_untouched: true,
        component_drift_warning,
    })
}

struct ReconcileStats {
    preserved: u32,
    restored: u32,
    removed: u32,
    toggled: u32,
}

fn reconcile_managed_dirs_to_snapshot(
    store_dir: &Path,
    game_dir: &Path,
    instance_id: &str,
    targets: &[SnapshotFileEntry],
) -> AppResult<(ReconcileStats, Vec<InstanceFileRow>, Vec<FsFileCacheRow>)> {
    let mut stats = ReconcileStats {
        preserved: 0,
        restored: 0,
        removed: 0,
        toggled: 0,
    };

    let target_map: HashMap<String, &SnapshotFileEntry> = targets
        .iter()
        .map(|t| (t.relative_path.to_ascii_lowercase(), t))
        .collect();

    let mut satisfied_lower: HashSet<String> = HashSet::new();

    for domain in ContentDomain::all() {
        let dir = game_dir.join(domain.as_dir_name());
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.file_type().is_symlink() {
                continue;
            }
            let disk_name = entry.file_name().to_string_lossy().to_string();
            if disk_name.starts_with('.') {
                continue;
            }
            let (base_name, disk_enabled) = strip_disabled_suffix(&disk_name);
            if !is_managed_filename(domain, base_name) {
                continue;
            }
            let logical_rel = format!("{}/{base_name}", domain.as_dir_name());
            let lower_key = logical_rel.to_ascii_lowercase();

            let Some(target) = target_map.get(&lower_key).copied() else {
                unlink_cas_entry(&path, None)?;
                stats.removed += 1;
                continue;
            };

            if satisfied_lower.contains(&lower_key) {
                unlink_cas_entry(&path, None)?;
                stats.removed += 1;
                continue;
            }

            let target_blob_path = blob_path_for_sha256(store_dir, &target.blob_sha256);
            let desired_disk =
                disk_path_for_instance_file(game_dir, &target.relative_path, target.enabled);

            let same_inode = stat_file_fingerprint(&path)
                .ok()
                .zip(stat_file_fingerprint(&target_blob_path).ok())
                .is_some_and(|(a, b)| a.same_physical_inode(b));

            let want_copy = target.link_mode.eq_ignore_ascii_case("copy");
            if same_inode && !want_copy {
                if disk_enabled == target.enabled && path == desired_disk {
                    stats.preserved += 1;
                } else {
                    rename_preserving_case_only_change(&path, &desired_disk)?;
                    stats.toggled += 1;
                }
                satisfied_lower.insert(lower_key);
            } else {
                unlink_cas_entry(&path, None)?;
            }
        }
    }

    let now = unix_timestamp_ms() as i64;
    let mut new_db_rows = Vec::with_capacity(targets.len());
    let mut new_cache_rows = Vec::with_capacity(targets.len());

    for target in targets {
        let lower_key = target.relative_path.to_ascii_lowercase();
        let blob_path = blob_path_for_sha256(store_dir, &target.blob_sha256);
        let desired_disk =
            disk_path_for_instance_file(game_dir, &target.relative_path, target.enabled);
        let want_copy = target.link_mode.eq_ignore_ascii_case("copy");

        let final_mode = if satisfied_lower.contains(&lower_key) {
            LinkMode::Hardlink
        } else {
            let m = materialize_blob_to_instance(&blob_path, &desired_disk, want_copy)?;
            stats.restored += 1;
            m
        };

        new_db_rows.push(InstanceFileRow {
            instance_id: instance_id.to_string(),
            relative_path: target.relative_path.clone(),
            blob_sha256: target.blob_sha256.clone(),
            link_mode: final_mode.as_str().to_string(),
            enabled: target.enabled,
            origin: target.origin.clone(),
            version_locked: target.version_locked,
            updated_at: now,
        });

        if let Ok(fp) = stat_file_fingerprint(&desired_disk) {
            let cache_rel = if target.enabled {
                target.relative_path.clone()
            } else {
                format!("{}.disabled", target.relative_path)
            };
            new_cache_rows.push(FsFileCacheRow {
                instance_id: instance_id.to_string(),
                relative_path: cache_rel,
                dev_id: fp.dev_id as i64,
                ino: fp.ino as i64,
                file_size: fp.file_size as i64,
                mtime_ms: fp.mtime_ms,
                blob_sha256: Some(target.blob_sha256.clone()),
                detected_ext: None,
                parse_error: None,
                updated_at: now,
            });
        }
    }

    Ok((stats, new_db_rows, new_cache_rows))
}

fn snapshot_component_to_row(
    instance_id: &str,
    c: &SnapshotComponentEntry,
) -> InstanceComponentRow {
    let (def_name, def_priority, def_important, def_dep_only) = match c.uid.as_str() {
        "net.minecraft" => ("Minecraft", 0i64, true, false),
        "org.lwjgl" => ("LWJGL 2", -20, false, false),
        "org.lwjgl3" => ("LWJGL 3", -20, false, false),
        "net.fabricmc.intermediary" => ("Intermediary Mappings", 10_000, false, true),
        "org.quiltmc.hashed" => ("Quilt Hashed Mappings", 10_000, false, true),
        "net.minecraftforge" => ("Forge", 30_000, false, false),
        "net.neoforged" => ("NeoForge", 30_000, false, false),
        "net.fabricmc.fabric-loader" => ("Fabric Loader", 30_000, false, false),
        "org.quiltmc.quilt-loader" => ("Quilt Loader", 30_000, false, false),
        "com.cleanroommc" => ("Cleanroom", 30_000, false, false),
        "net.legacyfabric.fabric-loader" => ("LegacyFabric", 30_000, false, false),
        "optifine.OptiFine" => ("OptiFine", 50_000, false, false),
        "com.mumfrey.liteloader" => ("LiteLoader", 60_000, false, false),
        _ => (c.uid.as_str(), 40_000, false, false),
    };
    InstanceComponentRow {
        instance_id: instance_id.to_string(),
        component_uid: c.uid.clone(),
        component_name: c
            .component_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| def_name.to_string()),
        version: c.version.clone(),
        priority_order: c.priority_order.unwrap_or(def_priority),
        important: c.important.unwrap_or(def_important),
        dependency_only: c.dependency_only.unwrap_or(def_dep_only),
        enabled: c.enabled,
        custom_patch_json: c.custom_patch_json.clone(),
    }
}
