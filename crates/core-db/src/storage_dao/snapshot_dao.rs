use std::collections::HashSet;

use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::instance_dao::derive_primary_loader_from_components;
use crate::storage_dao::{FsFileCacheRow, InstanceFileRow};
use crate::{Database, InstanceComponentRow, OverrideBaselineRow};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceSnapshotRow {
    pub id: String,
    pub instance_id: String,
    pub trigger_reason: String,
    pub manifest_json: String,
    pub config_archive_path: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceSnapshotSummaryRow {
    pub snapshot: InstanceSnapshotRow,
    pub pinned_blob_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceSnapshotLightSummaryRow {
    pub id: String,
    pub instance_id: String,
    pub trigger_reason: String,
    pub config_archive_path: Option<String>,
    pub created_at: i64,
    pub pinned_blob_count: i64,
    pub mod_count: i64,
    pub resourcepack_count: i64,
    pub shaderpack_count: i64,
    pub total_tracked_files: i64,
    /// Only `Some(...)` for pre-v3 legacy rows (`total_tracked_files < 0`) awaiting lazy backfill.
    pub legacy_manifest_json: Option<String>,
}

impl Database {
    /// Atomically inserts a snapshot, pins all referenced CAS blobs via native FK `snapshot_blob_refs`,
    /// and prunes excess automatic snapshots while ensuring `protected_snapshot_id` is never pruned.
    pub async fn create_snapshot_with_refs_protected(
        &self,
        snap: &InstanceSnapshotRow,
        blob_sha256s: &[String],
        auto_prune_limit: Option<usize>,
        protected_snapshot_id: Option<&str>,
    ) -> AppResult<Vec<String>> {
        self.create_snapshot_with_counts_and_refs_protected(
            snap,
            (0, 0, 0, -1),
            blob_sha256s,
            auto_prune_limit,
            protected_snapshot_id,
        )
        .await
    }

    pub async fn create_snapshot_with_counts_and_refs_protected(
        &self,
        snap: &InstanceSnapshotRow,
        counts: (i64, i64, i64, i64),
        blob_sha256s: &[String],
        auto_prune_limit: Option<usize>,
        protected_snapshot_id: Option<&str>,
    ) -> AppResult<Vec<String>> {
        let (mod_count, rp_count, sp_count, total_tracked) = counts;
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "INSERT INTO instance_snapshots
             (id, instance_id, trigger_reason, manifest_json, config_archive_path, created_at,
              mod_count, resourcepack_count, shaderpack_count, total_tracked_files)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&snap.id)
        .bind(&snap.instance_id)
        .bind(&snap.trigger_reason)
        .bind(&snap.manifest_json)
        .bind(&snap.config_archive_path)
        .bind(snap.created_at)
        .bind(mod_count)
        .bind(rp_count)
        .bind(sp_count)
        .bind(total_tracked)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        let unique_hashes: HashSet<&str> = blob_sha256s.iter().map(String::as_str).collect();
        for hash in unique_hashes {
            sqlx::query(
                "INSERT OR IGNORE INTO snapshot_blob_refs (snapshot_id, blob_sha256) VALUES (?, ?)",
            )
            .bind(&snap.id)
            .bind(hash)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }

        let mut pruned_archives = Vec::new();
        if let Some(limit) = auto_prune_limit
            && limit > 0
            && snap.trigger_reason.starts_with("[自动")
        {
            let old_rows = sqlx::query(
                "SELECT id, config_archive_path
                 FROM instance_snapshots
                 WHERE instance_id = ?
                   AND trigger_reason LIKE '[自动%'
                   AND (? IS NULL OR id != ?)
                 ORDER BY created_at DESC, id DESC
                 LIMIT -1 OFFSET ?",
            )
            .bind(&snap.instance_id)
            .bind(protected_snapshot_id)
            .bind(protected_snapshot_id)
            .bind(limit as i64)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

            for old in old_rows {
                let old_id: String = old.get("id");
                let old_archive: Option<String> = old.get("config_archive_path");
                sqlx::query("DELETE FROM instance_snapshots WHERE id = ?")
                    .bind(&old_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| AppError::Database(e.to_string()))?;
                if let Some(path) = old_archive {
                    pruned_archives.push(path);
                }
            }
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(pruned_archives)
    }

    /// Projects lightweight integer summary columns without reading 100 KB `manifest_json` blobs
    /// on modern rows (`total_tracked_files >= 0`).
    pub async fn list_instance_snapshot_light_summaries(
        &self,
        instance_id: &str,
    ) -> AppResult<Vec<InstanceSnapshotLightSummaryRow>> {
        let rows = sqlx::query(
            "SELECT s.id, s.instance_id, s.trigger_reason, s.config_archive_path, s.created_at,
                    s.mod_count, s.resourcepack_count, s.shaderpack_count, s.total_tracked_files,
                    CASE WHEN s.total_tracked_files < 0 THEN s.manifest_json ELSE NULL END AS legacy_manifest_json,
                    (SELECT COUNT(*) FROM snapshot_blob_refs r WHERE r.snapshot_id = s.id) AS pinned_blob_count
             FROM instance_snapshots s
             WHERE s.instance_id = ?
             ORDER BY s.created_at DESC",
        )
        .bind(instance_id)
        .fetch_all(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| InstanceSnapshotLightSummaryRow {
                id: r.get("id"),
                instance_id: r.get("instance_id"),
                trigger_reason: r.get("trigger_reason"),
                config_archive_path: r.get("config_archive_path"),
                created_at: r.get("created_at"),
                pinned_blob_count: r.get("pinned_blob_count"),
                mod_count: r.get("mod_count"),
                resourcepack_count: r.get("resourcepack_count"),
                shaderpack_count: r.get("shaderpack_count"),
                total_tracked_files: r.get("total_tracked_files"),
                legacy_manifest_json: r.get("legacy_manifest_json"),
            })
            .collect())
    }

    pub async fn backfill_snapshot_counts_batch(
        &self,
        updates: &[(String, i64, i64, i64, i64)],
    ) -> AppResult<()> {
        if updates.is_empty() {
            return Ok(());
        }
        let mut tx = self.begin_immediate().await?;
        for (snap_id, mods, rps, sps, total) in updates {
            sqlx::query(
                "UPDATE instance_snapshots
                 SET mod_count = ?, resourcepack_count = ?, shaderpack_count = ?, total_tracked_files = ?
                 WHERE id = ?",
            )
            .bind(*mods)
            .bind(*rps)
            .bind(*sps)
            .bind(*total)
            .bind(snap_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn list_instance_snapshots(
        &self,
        instance_id: &str,
    ) -> AppResult<Vec<InstanceSnapshotSummaryRow>> {
        let rows = sqlx::query(
            "SELECT s.id, s.instance_id, s.trigger_reason, s.manifest_json,
                    s.config_archive_path, s.created_at,
                    (SELECT COUNT(*) FROM snapshot_blob_refs r WHERE r.snapshot_id = s.id) AS pinned_blob_count
             FROM instance_snapshots s
             WHERE s.instance_id = ?
             ORDER BY s.created_at DESC",
        )
        .bind(instance_id)
        .fetch_all(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| InstanceSnapshotSummaryRow {
                snapshot: InstanceSnapshotRow {
                    id: r.get("id"),
                    instance_id: r.get("instance_id"),
                    trigger_reason: r.get("trigger_reason"),
                    manifest_json: r.get("manifest_json"),
                    config_archive_path: r.get("config_archive_path"),
                    created_at: r.get("created_at"),
                },
                pinned_blob_count: r.get("pinned_blob_count"),
            })
            .collect())
    }

    pub async fn get_instance_snapshot(
        &self,
        instance_id: &str,
        snapshot_id: &str,
    ) -> AppResult<Option<InstanceSnapshotRow>> {
        let row = sqlx::query(
            "SELECT id, instance_id, trigger_reason, manifest_json, config_archive_path, created_at
             FROM instance_snapshots
             WHERE instance_id = ? AND id = ?",
        )
        .bind(instance_id)
        .bind(snapshot_id)
        .fetch_optional(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(row.map(|r| InstanceSnapshotRow {
            id: r.get("id"),
            instance_id: r.get("instance_id"),
            trigger_reason: r.get("trigger_reason"),
            manifest_json: r.get("manifest_json"),
            config_archive_path: r.get("config_archive_path"),
            created_at: r.get("created_at"),
        }))
    }

    pub async fn delete_instance_snapshot(
        &self,
        instance_id: &str,
        snapshot_id: &str,
    ) -> AppResult<Option<String>> {
        let mut tx = self.begin_immediate().await?;
        let archive: Option<Option<String>> = sqlx::query_scalar(
            "SELECT config_archive_path FROM instance_snapshots WHERE instance_id = ? AND id = ?",
        )
        .bind(instance_id)
        .bind(snapshot_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        sqlx::query("DELETE FROM instance_snapshots WHERE instance_id = ? AND id = ?")
            .bind(instance_id)
            .bind(snapshot_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(archive.flatten())
    }

    /// Commits all SQLite state changes of a Time Machine snapshot rollback atomically
    /// inside a single `BEGIN IMMEDIATE` transaction, including `peer_sync_fingerprint`
    /// restoration (or reset for pre-P2P snapshots).
    #[allow(clippy::too_many_arguments)]
    pub async fn commit_snapshot_rollback_state_with_peer_sync(
        &self,
        instance_id: &str,
        files: &[InstanceFileRow],
        cache_rows: &[FsFileCacheRow],
        restore_modpack_state: Option<(Option<&str>, &[OverrideBaselineRow])>,
        restore_components: Option<(&str, &[InstanceComponentRow], bool)>,
        restore_peer_sync_fingerprint: Option<Option<&str>>,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;

        sqlx::query("DELETE FROM instance_files WHERE instance_id = ?")
            .bind(instance_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        for row in files {
            sqlx::query(
                "INSERT INTO instance_files
                 (instance_id, relative_path, blob_sha256, link_mode, enabled, origin, version_locked, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(instance_id)
            .bind(&row.relative_path)
            .bind(&row.blob_sha256)
            .bind(&row.link_mode)
            .bind(i64::from(row.enabled))
            .bind(&row.origin)
            .bind(i64::from(row.version_locked))
            .bind(row.updated_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }

        sqlx::query("DELETE FROM fs_file_cache WHERE instance_id = ?")
            .bind(instance_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        for row in cache_rows {
            sqlx::query(
                "INSERT INTO fs_file_cache
                 (instance_id, relative_path, dev_id, ino, file_size, mtime_ms,
                  blob_sha256, detected_ext, parse_error, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(instance_id)
            .bind(&row.relative_path)
            .bind(row.dev_id)
            .bind(row.ino)
            .bind(row.file_size)
            .bind(row.mtime_ms)
            .bind(&row.blob_sha256)
            .bind(&row.detected_ext)
            .bind(&row.parse_error)
            .bind(row.updated_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }

        sqlx::query("DELETE FROM pending_instance_mutations WHERE instance_id = ?")
            .bind(instance_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        if let Some((modpack_meta_json, baselines)) = restore_modpack_state {
            sqlx::query("DELETE FROM instance_override_baselines WHERE instance_id = ?")
                .bind(instance_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
            for b in baselines {
                sqlx::query(
                    "INSERT INTO instance_override_baselines
                     (instance_id, relative_path, pack_version_id, baseline_sha256, file_size, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?)",
                )
                .bind(instance_id)
                .bind(&b.relative_path)
                .bind(&b.pack_version_id)
                .bind(&b.baseline_sha256)
                .bind(b.file_size)
                .bind(b.updated_at)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
            }
            sqlx::query("UPDATE instances SET modpack_meta_json = ? WHERE id = ?")
                .bind(modpack_meta_json)
                .bind(instance_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
        }

        if let Some((mc_version, components, mark_pending_runtime)) = restore_components {
            sqlx::query("DELETE FROM instance_components WHERE instance_id = ?")
                .bind(instance_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
            for comp in components {
                sqlx::query(
                    "INSERT INTO instance_components
                     (instance_id, component_uid, component_name, version, priority_order,
                      important, dependency_only, enabled, custom_patch_json)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(instance_id)
                .bind(&comp.component_uid)
                .bind(&comp.component_name)
                .bind(&comp.version)
                .bind(comp.priority_order)
                .bind(i64::from(comp.important))
                .bind(i64::from(comp.dependency_only))
                .bind(i64::from(comp.enabled))
                .bind(&comp.custom_patch_json)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
            }
            let (primary_loader, primary_ver) = derive_primary_loader_from_components(components);
            if mark_pending_runtime {
                sqlx::query(
                    "UPDATE instances
                     SET mc_version = ?, primary_loader = ?, primary_loader_version = ?,
                         install_stage = 'pending_runtime'
                     WHERE id = ?",
                )
                .bind(mc_version)
                .bind(&primary_loader)
                .bind(&primary_ver)
                .bind(instance_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
            } else {
                sqlx::query(
                    "UPDATE instances
                     SET mc_version = ?, primary_loader = ?, primary_loader_version = ?
                     WHERE id = ?",
                )
                .bind(mc_version)
                .bind(&primary_loader)
                .bind(&primary_ver)
                .bind(instance_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
            }
        }

        if let Some(peer_fp) = restore_peer_sync_fingerprint {
            sqlx::query("UPDATE instances SET peer_sync_fingerprint = ? WHERE id = ?")
                .bind(peer_fp)
                .bind(instance_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }
}
