use core_types::{AppError, AppResult};

use crate::Database;

use super::cas_blob_dao::{CasBlobRow, row_to_cas_blob};

impl Database {
    /// Lists distinct `cas_blobs` referenced by `instance_id` whose `icon_sha1` is missing
    /// (`NULL` or `""`, plus `"none"` when `retry_confirmed_none == true`).
    pub async fn list_instance_blobs_missing_icons(
        &self,
        instance_id: &str,
        retry_confirmed_none: bool,
    ) -> AppResult<Vec<CasBlobRow>> {
        let sql = if retry_confirmed_none {
            "SELECT DISTINCT
                b.sha256, b.sha1, b.murmur2_fingerprint, b.file_size, b.resource_type,
                b.mod_id, b.mod_name, b.mod_version, b.loader_flags, b.provided_mod_ids_json,
                b.mixin_configs_json, b.max_class_major, b.icon_sha1,
                b.upstream_source, b.upstream_project_id, b.upstream_file_id, b.created_at
             FROM instance_files f
             JOIN cas_blobs b ON f.blob_sha256 = b.sha256
             WHERE f.instance_id = ?
               AND (b.icon_sha1 IS NULL OR b.icon_sha1 = '' OR b.icon_sha1 = 'none')"
        } else {
            "SELECT DISTINCT
                b.sha256, b.sha1, b.murmur2_fingerprint, b.file_size, b.resource_type,
                b.mod_id, b.mod_name, b.mod_version, b.loader_flags, b.provided_mod_ids_json,
                b.mixin_configs_json, b.max_class_major, b.icon_sha1,
                b.upstream_source, b.upstream_project_id, b.upstream_file_id, b.created_at
             FROM instance_files f
             JOIN cas_blobs b ON f.blob_sha256 = b.sha256
             WHERE f.instance_id = ?
               AND (b.icon_sha1 IS NULL OR b.icon_sha1 = '')"
        };

        let rows = sqlx::query(sql)
            .bind(instance_id)
            .fetch_all(self.read_pool())
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows.into_iter().map(row_to_cas_blob).collect())
    }

    /// Atomically persists a newly extracted/fetched `icon_sha1` (or `"none"` when upstream
    /// confirmed the project has no icon) onto `cas_blobs`.
    pub async fn set_cas_blob_icon_sha1(&self, sha256: &str, icon_sha1: &str) -> AppResult<()> {
        self.set_cas_blob_icons_batch(&[(sha256.to_string(), icon_sha1.to_string())])
            .await
            .map(|_| ())
    }

    /// Commits a batch of `(sha256, icon_sha1)` updates inside a single `BEGIN IMMEDIATE`
    /// transaction, eliminating hundreds of serialized WAL commits during modpack icon backfill.
    pub async fn set_cas_blob_icons_batch(&self, updates: &[(String, String)]) -> AppResult<u64> {
        if updates.is_empty() {
            return Ok(0);
        }
        let mut tx = self.begin_immediate().await?;
        let mut affected = 0u64;
        for (sha256, icon_sha1) in updates {
            let res = sqlx::query("UPDATE cas_blobs SET icon_sha1 = ? WHERE sha256 = ?")
                .bind(icon_sha1)
                .bind(sha256)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
            affected += res.rows_affected();
        }
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(affected)
    }

    /// Clears historical `"none"` icon tombstones when the backfill algorithm version upgrades.
    pub async fn reset_all_none_icon_tombstones(&self) -> AppResult<u64> {
        let mut tx = self.begin_immediate().await?;
        let res = sqlx::query("UPDATE cas_blobs SET icon_sha1 = NULL WHERE icon_sha1 = 'none'")
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(res.rows_affected())
    }
}
