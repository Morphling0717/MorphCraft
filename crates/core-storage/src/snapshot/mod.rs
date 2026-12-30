mod config_archive;
mod rollback;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use core_db::{Database, InstanceRow, InstanceSnapshotRow};
use core_types::{AppError, AppResult, ResolvedAppPaths, SafeJsUint, unix_timestamp_ms};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use specta::Type;
use tracing::info;
use uuid::Uuid;

use crate::sync::{ContentDomain, sync_instance_content};

use self::config_archive::pack_config_dirs_tar_zst;
pub use self::rollback::rollback_instance_snapshot;

/// Auto-prune automatic protection snapshots (`trigger_reason` starting with `[自动`) beyond 15.
pub const MAX_AUTO_SNAPSHOTS_PER_INSTANCE: usize = 15;

type RememberedPathsState = (HashMap<String, ResolvedAppPaths>, Option<ResolvedAppPaths>);

static REMEMBERED_PATHS: OnceLock<RwLock<RememberedPathsState>> = OnceLock::new();

pub(crate) fn remember_app_paths(instance_id: &str, paths: &ResolvedAppPaths) {
    let lock = REMEMBERED_PATHS.get_or_init(|| RwLock::new((HashMap::new(), None)));
    let mut guard = lock.write();
    guard.0.insert(instance_id.to_string(), paths.clone());
    guard.1 = Some(paths.clone());
}

fn lookup_remembered_paths(instance_id: &str) -> Option<ResolvedAppPaths> {
    if let Some(lock) = REMEMBERED_PATHS.get() {
        let guard = lock.read();
        if let Some(p) = guard.0.get(instance_id) {
            return Some(p.clone());
        }
        if let Some(p) = &guard.1 {
            return Some(p.clone());
        }
    }
    ResolvedAppPaths::resolve_current().ok()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotComponentEntry {
    pub uid: String,
    pub version: String,
    pub enabled: bool,
    #[serde(default)]
    pub component_name: Option<String>,
    #[serde(default)]
    pub priority_order: Option<i64>,
    #[serde(default)]
    pub important: Option<bool>,
    #[serde(default)]
    pub dependency_only: Option<bool>,
    #[serde(default)]
    pub custom_patch_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFileEntry {
    pub relative_path: String,
    pub blob_sha256: String,
    pub enabled: bool,
    pub link_mode: String,
    pub origin: String,
    pub version_locked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotManifestV1 {
    pub schema_version: u32,
    pub mc_version: String,
    pub primary_loader: String,
    #[serde(default)]
    pub primary_loader_version: Option<String>,
    pub components: Vec<SnapshotComponentEntry>,
    pub files: Vec<SnapshotFileEntry>,
    pub config_dirs_included: Vec<String>,
    pub config_archive_bytes: u64,
    #[serde(default)]
    pub config_skipped_files: u32,
    #[serde(default)]
    pub captures_modpack_state: bool,
    #[serde(default)]
    pub modpack_meta_json: Option<String>,
    #[serde(default)]
    pub override_baselines: Vec<core_db::OverrideBaselineRow>,
    #[serde(default)]
    pub captures_peer_sync_state: bool,
    #[serde(default)]
    pub peer_sync_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstanceSnapshotDto {
    pub id: String,
    pub instance_id: String,
    pub trigger_reason: String,
    pub is_auto: bool,
    pub created_at_ms: SafeJsUint,
    pub total_files: u32,
    pub mod_count: u32,
    pub resourcepack_count: u32,
    pub shaderpack_count: u32,
    pub pinned_blob_count: u32,
    pub config_archive_bytes: SafeJsUint,
    pub has_config_archive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RollbackReportDto {
    pub target_snapshot_id: String,
    pub pre_rollback_backup_id: String,
    pub preserved_files: u32,
    pub restored_files: u32,
    pub removed_files: u32,
    pub toggled_files: u32,
    pub config_restored: bool,
    pub saves_untouched: bool,
    pub component_drift_warning: Option<String>,
}

/// Resolves a stored `config_archive_path` from `instance_snapshots` into an on-disk `PathBuf`,
/// supporting both portable relative paths under `paths.instances_dir`
/// (`<instance_id>/snapshots/<snap_id>_config.tar.zst` or `snapshots/<filename>`)
/// and relocated legacy absolute paths when a portable launcher folder is moved across drives.
pub fn resolve_snapshot_archive_path(
    paths: &ResolvedAppPaths,
    instance_id: &str,
    stored_path: &str,
) -> PathBuf {
    let trimmed = stored_path.trim();
    let norm = trimmed.replace('\\', "/");
    let has_drive_prefix = norm.as_bytes().get(1) == Some(&b':')
        && norm.as_bytes().first().is_some_and(u8::is_ascii_alphabetic);
    let is_rooted = norm.starts_with('/') || has_drive_prefix || Path::new(trimmed).is_absolute();

    if !is_rooted {
        let has_parent_dir = Path::new(&norm)
            .components()
            .any(|c| matches!(c, Component::ParentDir));
        if !has_parent_dir {
            if norm.starts_with("snapshots/") {
                let under_inst = paths.instances_dir.join(instance_id).join(&norm);
                let under_root = paths.instances_dir.join(&norm);
                if under_inst.is_file() || !under_root.is_file() {
                    return under_inst;
                }
                return under_root;
            }
            let primary = paths.instances_dir.join(&norm);
            if primary.is_file() {
                return primary;
            }
            if let Some((_, fname)) = norm.rsplit_once("/snapshots/")
                && is_single_safe_filename(fname)
            {
                let relocated = paths
                    .instances_dir
                    .join(instance_id)
                    .join("snapshots")
                    .join(fname);
                if relocated.is_file() {
                    return relocated;
                }
            }
            return primary;
        }
    }

    let direct = PathBuf::from(trimmed);
    if direct.is_file() {
        return direct;
    }

    let inst_marker = format!("/{instance_id}/snapshots/");
    if let Some((_, fname)) = norm.rsplit_once(&inst_marker)
        && is_single_safe_filename(fname)
    {
        return paths
            .instances_dir
            .join(instance_id)
            .join("snapshots")
            .join(fname);
    }
    if let Some((_, fname)) = norm.rsplit_once("/snapshots/")
        && is_single_safe_filename(fname)
    {
        return paths
            .instances_dir
            .join(instance_id)
            .join("snapshots")
            .join(fname);
    }

    direct
}

fn is_single_safe_filename(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && !name.contains("..")
        && !name.contains(['/', '\\', ':', '\0'])
}

/// Creates a point-in-time Time Machine snapshot for `instance`:
/// 1. Runs fast incremental `sync_instance_content` so externally dropped mods are included;
/// 2. Archives only allowlisted config dirs (`config/`, `defaultconfigs/`, `kubejs/`, no symlinks,
///    capped at 128 MiB) to `instances/<id>/snapshots/<snap_id>_config.tar.zst`, storing its
///    portable relative path `<instance_id>/snapshots/<snap_id>_config.tar.zst` in SQLite;
/// 3. Captures `modpack_meta_json`, `override_baselines`, and `peer_sync_fingerprint`;
/// 4. Commits `instance_snapshots` + `snapshot_blob_refs` (`ON DELETE RESTRICT`) in one transaction
///    and prunes oldest `[自动%` snapshots beyond `MAX_AUTO_SNAPSHOTS_PER_INSTANCE`.
pub async fn create_instance_snapshot(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance: &InstanceRow,
    game_dir: &Path,
    trigger_reason: &str,
    is_running: bool,
) -> AppResult<InstanceSnapshotDto> {
    create_instance_snapshot_with_protection(
        db,
        paths,
        instance,
        game_dir,
        trigger_reason,
        is_running,
        None,
    )
    .await
}

pub(super) async fn create_instance_snapshot_with_protection(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance: &InstanceRow,
    game_dir: &Path,
    trigger_reason: &str,
    is_running: bool,
    protected_snapshot_id: Option<&str>,
) -> AppResult<InstanceSnapshotDto> {
    remember_app_paths(&instance.id, paths);

    let reason = trigger_reason.trim();
    let trigger_reason = if reason.is_empty() {
        "手动备份".to_string()
    } else {
        reason.to_string()
    };

    let _ = sync_instance_content(db, paths, &instance.id, game_dir, is_running).await?;

    let fresh_inst = db
        .get_instance(&instance.id)
        .await?
        .unwrap_or_else(|| instance.clone());

    let files = db.list_instance_files(&fresh_inst.id).await?;
    let components = db.list_instance_components(&fresh_inst.id).await?;
    let override_baselines = db.list_override_baselines(&fresh_inst.id).await?;

    let snap_id = Uuid::now_v7().to_string();
    let archive_rel_path = format!("{}/snapshots/{snap_id}_config.tar.zst", fresh_inst.id);
    let archive_path = paths.instances_dir.join(&archive_rel_path);

    let game_dir_c = game_dir.to_path_buf();
    let archive_c = archive_path.clone();
    let (included_dirs, archive_bytes, skipped_config_files) =
        tokio::task::spawn_blocking(move || pack_config_dirs_tar_zst(&game_dir_c, &archive_c))
            .await
            .map_err(|e| AppError::Internal(format!("配置快照归档线程异常: {e}")))??;

    let config_archive_path_opt = (!included_dirs.is_empty()).then_some(archive_rel_path);

    let snap_files: Vec<SnapshotFileEntry> = files
        .iter()
        .map(|f| SnapshotFileEntry {
            relative_path: f.relative_path.clone(),
            blob_sha256: f.blob_sha256.clone(),
            enabled: f.enabled,
            link_mode: f.link_mode.clone(),
            origin: f.origin.clone(),
            version_locked: f.version_locked,
        })
        .collect();

    let manifest = SnapshotManifestV1 {
        schema_version: 1,
        mc_version: fresh_inst.mc_version.clone(),
        primary_loader: fresh_inst.primary_loader.clone(),
        primary_loader_version: fresh_inst.primary_loader_version.clone(),
        components: components
            .into_iter()
            .map(|c| SnapshotComponentEntry {
                uid: c.component_uid,
                version: c.version,
                enabled: c.enabled,
                component_name: Some(c.component_name),
                priority_order: Some(c.priority_order),
                important: Some(c.important),
                dependency_only: Some(c.dependency_only),
                custom_patch_json: c.custom_patch_json,
            })
            .collect(),
        files: snap_files,
        config_dirs_included: included_dirs,
        config_archive_bytes: archive_bytes,
        config_skipped_files: skipped_config_files,
        captures_modpack_state: true,
        modpack_meta_json: fresh_inst.modpack_meta_json.clone(),
        override_baselines,
        captures_peer_sync_state: true,
        peer_sync_fingerprint: fresh_inst.peer_sync_fingerprint.clone(),
    };

    let manifest_json = serde_json::to_string(&manifest)?;
    let blob_hashes: Vec<String> = files.iter().map(|f| f.blob_sha256.clone()).collect();
    let pinned_unique: HashSet<&str> = blob_hashes.iter().map(String::as_str).collect();
    let pinned_count = pinned_unique.len() as u32;
    let now = unix_timestamp_ms() as i64;

    let row = InstanceSnapshotRow {
        id: snap_id.clone(),
        instance_id: fresh_inst.id.clone(),
        trigger_reason: trigger_reason.clone(),
        manifest_json,
        config_archive_path: config_archive_path_opt,
        created_at: now,
    };

    let pruned_archives = db
        .create_snapshot_with_refs_protected(
            &row,
            &blob_hashes,
            Some(MAX_AUTO_SNAPSHOTS_PER_INSTANCE),
            protected_snapshot_id,
        )
        .await?;

    if !pruned_archives.is_empty() {
        let resolved_pruned: Vec<PathBuf> = pruned_archives
            .into_iter()
            .map(|stored| resolve_snapshot_archive_path(paths, &fresh_inst.id, &stored))
            .collect();
        let _ = tokio::task::spawn_blocking(move || {
            for p in resolved_pruned {
                let _ = fs::remove_file(p);
            }
        })
        .await;
    }

    info!(
        instance_id = %instance.id,
        snapshot_id = %snap_id,
        files = manifest.files.len(),
        config_bytes = archive_bytes,
        "Created instance Time Machine snapshot"
    );

    Ok(manifest_to_dto(&row, &manifest, pinned_count))
}

/// Lists all Time Machine snapshots for an instance (newest first).
pub async fn list_instance_snapshots_dtos(
    db: &Database,
    instance_id: &str,
) -> AppResult<Vec<InstanceSnapshotDto>> {
    let rows = db.list_instance_snapshots(instance_id).await?;
    let mut out = Vec::with_capacity(rows.len());
    for summary in rows {
        let manifest: SnapshotManifestV1 = serde_json::from_str(&summary.snapshot.manifest_json)
            .unwrap_or_else(|_| SnapshotManifestV1 {
                schema_version: 1,
                mc_version: String::new(),
                primary_loader: String::new(),
                primary_loader_version: None,
                components: Vec::new(),
                files: Vec::new(),
                config_dirs_included: Vec::new(),
                config_archive_bytes: 0,
                config_skipped_files: 0,
                captures_modpack_state: false,
                modpack_meta_json: None,
                override_baselines: Vec::new(),
                captures_peer_sync_state: false,
                peer_sync_fingerprint: None,
            });
        out.push(manifest_to_dto(
            &summary.snapshot,
            &manifest,
            summary.pinned_blob_count.max(0) as u32,
        ));
    }
    Ok(out)
}

/// Deletes a snapshot (native `ON DELETE CASCADE` frees `snapshot_blob_refs`) and its `.tar.zst`,
/// resolving both portable relative paths and relocated legacy absolute archive paths.
pub async fn delete_instance_snapshot_and_archive(
    db: &Database,
    instance_id: &str,
    snapshot_id: &str,
) -> AppResult<bool> {
    let archive = db
        .delete_instance_snapshot(instance_id, snapshot_id)
        .await?;
    if let Some(stored_path) = archive {
        let resolved = lookup_remembered_paths(instance_id)
            .map(|p| resolve_snapshot_archive_path(&p, instance_id, &stored_path))
            .unwrap_or_else(|| PathBuf::from(&stored_path));
        let _ = tokio::task::spawn_blocking(move || {
            let _ = fs::remove_file(resolved);
        })
        .await;
    }
    Ok(true)
}

fn manifest_to_dto(
    row: &InstanceSnapshotRow,
    manifest: &SnapshotManifestV1,
    pinned_blob_count: u32,
) -> InstanceSnapshotDto {
    let mut mod_count = 0u32;
    let mut resourcepack_count = 0u32;
    let mut shaderpack_count = 0u32;
    for f in &manifest.files {
        match ContentDomain::from_relative_path(&f.relative_path) {
            Some(ContentDomain::Mods) => mod_count += 1,
            Some(ContentDomain::ResourcePacks) => resourcepack_count += 1,
            Some(ContentDomain::ShaderPacks) => shaderpack_count += 1,
            None => {}
        }
    }

    InstanceSnapshotDto {
        id: row.id.clone(),
        instance_id: row.instance_id.clone(),
        trigger_reason: row.trigger_reason.clone(),
        is_auto: row.trigger_reason.starts_with("[自动"),
        created_at_ms: SafeJsUint::new_saturating(row.created_at.max(0) as u64),
        total_files: manifest.files.len() as u32,
        mod_count,
        resourcepack_count,
        shaderpack_count,
        pinned_blob_count,
        config_archive_bytes: SafeJsUint::new_saturating(manifest.config_archive_bytes),
        has_config_archive: row.config_archive_path.is_some(),
    }
}
