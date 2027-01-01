use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Database;
use crate::storage_dao::cas_blob_dao::{CasBlobRow, row_to_cas_blob};
use crate::storage_dao::fs_cache_dao::FsFileCacheRow;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceFileRow {
    pub instance_id: String,
    pub relative_path: String,
    pub blob_sha256: String,
    pub link_mode: String,
    pub enabled: bool,
    pub origin: String,
    pub version_locked: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceContentJoinedRow {
    pub file: InstanceFileRow,
    pub blob: CasBlobRow,
}

impl Database {
    pub async fn list_instance_files(&self, instance_id: &str) -> AppResult<Vec<InstanceFileRow>> {
        let rows = sqlx::query(
            "SELECT instance_id, relative_path, blob_sha256, link_mode, enabled,
                    origin, version_locked, updated_at
             FROM instance_files
             WHERE instance_id = ?
             ORDER BY relative_path ASC",
        )
        .bind(instance_id)
        .fetch_all(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(rows.into_iter().map(row_to_instance_file).collect())
    }

    pub async fn list_instance_files_with_blobs(
        &self,
        instance_id: &str,
        domain_prefix: Option<&str>,
    ) -> AppResult<Vec<InstanceContentJoinedRow>> {
        let rows = if let Some(prefix) = domain_prefix {
            let lower_bound = format!("{prefix}/");
            let upper_bound = format!("{prefix}0");
            sqlx::query(
                "SELECT f.instance_id, f.relative_path, f.blob_sha256, f.link_mode, f.enabled,
                        f.origin, f.version_locked, f.updated_at,
                        cb.sha256, cb.sha1, cb.murmur2_fingerprint, cb.file_size, cb.resource_type,
                        cb.mod_id, cb.mod_name, cb.mod_version, cb.loader_flags,
                        cb.provided_mod_ids_json, cb.mixin_configs_json, cb.max_class_major,
                        cb.icon_sha1, cb.upstream_source, cb.upstream_project_id,
                        cb.upstream_file_id, cb.created_at
                 FROM instance_files f
                 JOIN cas_blobs cb ON cb.sha256 = f.blob_sha256
                 WHERE f.instance_id = ? AND f.relative_path >= ? AND f.relative_path < ?
                 ORDER BY f.enabled DESC, LOWER(COALESCE(cb.mod_name, f.relative_path)) ASC",
            )
            .bind(instance_id)
            .bind(lower_bound)
            .bind(upper_bound)
            .fetch_all(self.read_pool())
            .await
            .map_err(|e| AppError::Database(e.to_string()))?
        } else {
            sqlx::query(
                "SELECT f.instance_id, f.relative_path, f.blob_sha256, f.link_mode, f.enabled,
                        f.origin, f.version_locked, f.updated_at,
                        cb.sha256, cb.sha1, cb.murmur2_fingerprint, cb.file_size, cb.resource_type,
                        cb.mod_id, cb.mod_name, cb.mod_version, cb.loader_flags,
                        cb.provided_mod_ids_json, cb.mixin_configs_json, cb.max_class_major,
                        cb.icon_sha1, cb.upstream_source, cb.upstream_project_id,
                        cb.upstream_file_id, cb.created_at
                 FROM instance_files f
                 JOIN cas_blobs cb ON cb.sha256 = f.blob_sha256
                 WHERE f.instance_id = ?
                 ORDER BY f.relative_path ASC",
            )
            .bind(instance_id)
            .fetch_all(self.read_pool())
            .await
            .map_err(|e| AppError::Database(e.to_string()))?
        };

        Ok(rows
            .into_iter()
            .map(|r| InstanceContentJoinedRow {
                file: InstanceFileRow {
                    instance_id: r.get("instance_id"),
                    relative_path: r.get("relative_path"),
                    blob_sha256: r.get("blob_sha256"),
                    link_mode: r.get("link_mode"),
                    enabled: r.get::<i64, _>("enabled") != 0,
                    origin: r.get("origin"),
                    version_locked: r.get::<i64, _>("version_locked") != 0,
                    updated_at: r.get("updated_at"),
                },
                blob: row_to_cas_blob(r),
            })
            .collect())
    }

    pub async fn get_instance_file(
        &self,
        instance_id: &str,
        relative_path: &str,
    ) -> AppResult<Option<InstanceFileRow>> {
        let row = sqlx::query(
            "SELECT instance_id, relative_path, blob_sha256, link_mode, enabled,
                    origin, version_locked, updated_at
             FROM instance_files
             WHERE instance_id = ? AND relative_path = ?",
        )
        .bind(instance_id)
        .bind(relative_path)
        .fetch_optional(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(row.map(row_to_instance_file))
    }

    pub async fn upsert_instance_file(&self, row: &InstanceFileRow) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        if cfg!(any(target_os = "windows", target_os = "macos")) {
            sqlx::query(
                "DELETE FROM instance_files
                 WHERE instance_id = ? AND relative_path = ? COLLATE NOCASE AND relative_path != ?",
            )
            .bind(&row.instance_id)
            .bind(&row.relative_path)
            .bind(&row.relative_path)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }

        let changed_or_new: bool = if row.origin != "p2p_sync" {
            let prev: Option<(String, i64)> = sqlx::query_as(
                "SELECT blob_sha256, enabled FROM instance_files WHERE instance_id = ? AND relative_path = ?",
            )
            .bind(&row.instance_id)
            .bind(&row.relative_path)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
            match prev {
                Some((prev_sha, prev_en)) => {
                    prev_sha != row.blob_sha256 || (prev_en != 0) != row.enabled
                }
                None => true,
            }
        } else {
            false
        };

        upsert_instance_file_tx(&mut tx, row).await?;

        if changed_or_new {
            clear_peer_sync_fingerprint_tx(&mut tx, &row.instance_id).await?;
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    /// Commits a batch of `InstanceFileRow` + `FsFileCacheRow` + obsolete path removals inside ONE
    /// `BEGIN IMMEDIATE` transaction (eliminating 400–1,200 separate commits during pack deploy/sync).
    pub async fn commit_instance_files_and_cache_batch(
        &self,
        instance_id: &str,
        file_upserts: &[InstanceFileRow],
        cache_upserts: &[FsFileCacheRow],
        deleted_file_paths: &[String],
        deleted_cache_paths: &[String],
        clear_peer_sync: bool,
    ) -> AppResult<()> {
        if file_upserts.is_empty()
            && cache_upserts.is_empty()
            && deleted_file_paths.is_empty()
            && deleted_cache_paths.is_empty()
            && !clear_peer_sync
        {
            return Ok(());
        }

        let mut tx = self.begin_immediate().await?;
        for rel in deleted_file_paths {
            sqlx::query("DELETE FROM instance_files WHERE instance_id = ? AND relative_path = ?")
                .bind(instance_id)
                .bind(rel)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
        }
        for rel in deleted_cache_paths {
            sqlx::query("DELETE FROM fs_file_cache WHERE instance_id = ? AND relative_path = ?")
                .bind(instance_id)
                .bind(rel)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
        }
        for row in file_upserts {
            if cfg!(any(target_os = "windows", target_os = "macos")) {
                sqlx::query(
                    "DELETE FROM instance_files
                     WHERE instance_id = ? AND relative_path = ? COLLATE NOCASE AND relative_path != ?",
                )
                .bind(&row.instance_id)
                .bind(&row.relative_path)
                .bind(&row.relative_path)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
            }
            upsert_instance_file_tx(&mut tx, row).await?;
        }
        for c in cache_upserts {
            sqlx::query(
                "INSERT INTO fs_file_cache
                 (instance_id, relative_path, dev_id, ino, file_size, mtime_ms,
                  blob_sha256, detected_ext, parse_error, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(instance_id, relative_path) DO UPDATE SET
                  dev_id = excluded.dev_id,
                  ino = excluded.ino,
                  file_size = excluded.file_size,
                  mtime_ms = excluded.mtime_ms,
                  blob_sha256 = excluded.blob_sha256,
                  detected_ext = excluded.detected_ext,
                  parse_error = excluded.parse_error,
                  updated_at = excluded.updated_at",
            )
            .bind(&c.instance_id)
            .bind(&c.relative_path)
            .bind(c.dev_id)
            .bind(c.ino)
            .bind(c.file_size)
            .bind(c.mtime_ms)
            .bind(&c.blob_sha256)
            .bind(&c.detected_ext)
            .bind(&c.parse_error)
            .bind(c.updated_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }

        if clear_peer_sync {
            clear_peer_sync_fingerprint_tx(&mut tx, instance_id).await?;
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn set_instance_file_enabled(
        &self,
        instance_id: &str,
        relative_path: &str,
        enabled: bool,
        updated_at: i64,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        let res = sqlx::query(
            "UPDATE instance_files SET enabled = ?, updated_at = ?
             WHERE instance_id = ? AND relative_path = ? AND enabled != ?",
        )
        .bind(i64::from(enabled))
        .bind(updated_at)
        .bind(instance_id)
        .bind(relative_path)
        .bind(i64::from(enabled))
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        if res.rows_affected() > 0 {
            clear_peer_sync_fingerprint_tx(&mut tx, instance_id).await?;
        }
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn set_instance_file_version_locked(
        &self,
        instance_id: &str,
        relative_path: &str,
        locked: bool,
        updated_at: i64,
    ) -> AppResult<bool> {
        let mut tx = self.begin_immediate().await?;
        let res = sqlx::query(
            "UPDATE instance_files SET version_locked = ?, updated_at = ?
             WHERE instance_id = ? AND relative_path = ?",
        )
        .bind(i64::from(locked))
        .bind(updated_at)
        .bind(instance_id)
        .bind(relative_path)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn set_instance_file_link_mode(
        &self,
        instance_id: &str,
        relative_path: &str,
        link_mode: &str,
        updated_at: i64,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "UPDATE instance_files SET link_mode = ?, updated_at = ?
             WHERE instance_id = ? AND relative_path = ?",
        )
        .bind(link_mode)
        .bind(updated_at)
        .bind(instance_id)
        .bind(relative_path)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn delete_instance_file(
        &self,
        instance_id: &str,
        relative_path: &str,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        let res =
            sqlx::query("DELETE FROM instance_files WHERE instance_id = ? AND relative_path = ?")
                .bind(instance_id)
                .bind(relative_path)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
        if res.rows_affected() > 0 {
            clear_peer_sync_fingerprint_tx(&mut tx, instance_id).await?;
        }
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn rename_instance_file_relative_path(
        &self,
        instance_id: &str,
        old_relative_path: &str,
        new_relative_path: &str,
        updated_at: i64,
    ) -> AppResult<bool> {
        if old_relative_path == new_relative_path {
            return Ok(true);
        }
        let mut tx = self.begin_immediate().await?;
        if cfg!(any(target_os = "windows", target_os = "macos")) {
            sqlx::query(
                "DELETE FROM instance_files
                 WHERE instance_id = ? AND relative_path = ? COLLATE NOCASE AND relative_path != ?",
            )
            .bind(instance_id)
            .bind(new_relative_path)
            .bind(old_relative_path)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        } else {
            sqlx::query("DELETE FROM instance_files WHERE instance_id = ? AND relative_path = ?")
                .bind(instance_id)
                .bind(new_relative_path)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
        }
        let res = sqlx::query(
            "UPDATE instance_files
             SET relative_path = ?, updated_at = ?
             WHERE instance_id = ? AND relative_path = ?",
        )
        .bind(new_relative_path)
        .bind(updated_at)
        .bind(instance_id)
        .bind(old_relative_path)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        for old_cache in [
            old_relative_path.to_string(),
            format!("{old_relative_path}.disabled"),
        ] {
            sqlx::query("DELETE FROM fs_file_cache WHERE instance_id = ? AND relative_path = ?")
                .bind(instance_id)
                .bind(old_cache)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
        }
        if res.rows_affected() > 0 && !old_relative_path.eq_ignore_ascii_case(new_relative_path) {
            clear_peer_sync_fingerprint_tx(&mut tx, instance_id).await?;
        }
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }
}

async fn upsert_instance_file_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    row: &InstanceFileRow,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO instance_files
         (instance_id, relative_path, blob_sha256, link_mode, enabled, origin, version_locked, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(instance_id, relative_path) DO UPDATE SET
          blob_sha256 = excluded.blob_sha256,
          link_mode = excluded.link_mode,
          enabled = excluded.enabled,
          origin = excluded.origin,
          version_locked = excluded.version_locked,
          updated_at = excluded.updated_at",
    )
    .bind(&row.instance_id)
    .bind(&row.relative_path)
    .bind(&row.blob_sha256)
    .bind(&row.link_mode)
    .bind(i64::from(row.enabled))
    .bind(&row.origin)
    .bind(i64::from(row.version_locked))
    .bind(row.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

pub(crate) async fn clear_peer_sync_fingerprint_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    instance_id: &str,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE instances SET peer_sync_fingerprint = NULL
         WHERE id = ? AND peer_sync_fingerprint IS NOT NULL",
    )
    .bind(instance_id)
    .execute(&mut **tx)
    .await
    .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

pub(super) fn row_to_instance_file(r: sqlx::sqlite::SqliteRow) -> InstanceFileRow {
    InstanceFileRow {
        instance_id: r.get("instance_id"),
        relative_path: r.get("relative_path"),
        blob_sha256: r.get("blob_sha256"),
        link_mode: r.get("link_mode"),
        enabled: r.get::<i64, _>("enabled") != 0,
        origin: r.get("origin"),
        version_locked: r.get::<i64, _>("version_locked") != 0,
        updated_at: r.get("updated_at"),
    }
}
