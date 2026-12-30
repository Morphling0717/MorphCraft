use std::collections::HashSet;

use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Database;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CasBlobRow {
    pub sha256: String,
    pub sha1: String,
    pub murmur2_fingerprint: Option<i64>,
    pub file_size: i64,
    pub resource_type: String,
    pub mod_id: Option<String>,
    pub mod_name: Option<String>,
    pub mod_version: Option<String>,
    pub loader_flags: Option<String>,
    pub provided_mod_ids_json: Option<String>,
    pub mixin_configs_json: Option<String>,
    pub max_class_major: Option<i64>,
    pub icon_sha1: Option<String>,
    pub upstream_source: Option<String>,
    pub upstream_project_id: Option<String>,
    pub upstream_file_id: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CasStorageStatsRow {
    pub unique_blobs: i64,
    pub physical_bytes: i64,
    pub instance_links_count: i64,
    pub logical_instance_bytes: i64,
    pub hardlinked_files_count: i64,
    pub copied_files_count: i64,
    pub saved_bytes: i64,
    pub unreferenced_blobs_count: i64,
    pub unreferenced_bytes: i64,
}

impl Database {
    pub async fn upsert_cas_blob(&self, blob: &CasBlobRow) -> AppResult<()> {
        self.upsert_cas_blob_and_pin_job(blob, None).await
    }

    /// Atomically upserts a `cas_blobs` record AND optionally pins it to an active `install_jobs`
    /// row inside the same `BEGIN IMMEDIATE` transaction (eliminating any race with aggressive GC).
    /// Authoritative platform provenance (`modrinth` / `curseforge`) is updated as an atomic tuple,
    /// never overwritten by local pseudo-sources, and preserves an existing `upstream_file_id` when
    /// the same `(upstream_source, upstream_project_id)` is re-upserted with `upstream_file_id = None`.
    pub async fn upsert_cas_blob_and_pin_job(
        &self,
        blob: &CasBlobRow,
        pin_job_id: Option<&str>,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "INSERT INTO cas_blobs
             (sha256, sha1, murmur2_fingerprint, file_size, resource_type,
              mod_id, mod_name, mod_version, loader_flags, provided_mod_ids_json,
              mixin_configs_json, max_class_major, icon_sha1,
              upstream_source, upstream_project_id, upstream_file_id, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(sha256) DO UPDATE SET
              murmur2_fingerprint = COALESCE(excluded.murmur2_fingerprint, cas_blobs.murmur2_fingerprint),
              resource_type = CASE WHEN excluded.resource_type != 'unknown' THEN excluded.resource_type ELSE cas_blobs.resource_type END,
              mod_id = COALESCE(excluded.mod_id, cas_blobs.mod_id),
              mod_name = COALESCE(excluded.mod_name, cas_blobs.mod_name),
              mod_version = COALESCE(excluded.mod_version, cas_blobs.mod_version),
              loader_flags = COALESCE(excluded.loader_flags, cas_blobs.loader_flags),
              provided_mod_ids_json = COALESCE(excluded.provided_mod_ids_json, cas_blobs.provided_mod_ids_json),
              mixin_configs_json = COALESCE(excluded.mixin_configs_json, cas_blobs.mixin_configs_json),
              max_class_major = COALESCE(excluded.max_class_major, cas_blobs.max_class_major),
              icon_sha1 = COALESCE(excluded.icon_sha1, cas_blobs.icon_sha1),
              upstream_source = CASE
                WHEN excluded.upstream_source IN ('modrinth', 'curseforge')
                  AND (cas_blobs.upstream_source IS NULL
                       OR cas_blobs.upstream_source NOT IN ('modrinth', 'curseforge')
                       OR excluded.upstream_project_id IS NOT NULL)
                THEN excluded.upstream_source
                WHEN cas_blobs.upstream_source IS NULL
                THEN excluded.upstream_source
                ELSE cas_blobs.upstream_source
              END,
              upstream_project_id = CASE
                WHEN excluded.upstream_source IN ('modrinth', 'curseforge')
                  AND (cas_blobs.upstream_source IS NULL
                       OR cas_blobs.upstream_source NOT IN ('modrinth', 'curseforge')
                       OR excluded.upstream_project_id IS NOT NULL)
                THEN excluded.upstream_project_id
                WHEN cas_blobs.upstream_source IS NULL
                THEN excluded.upstream_project_id
                ELSE cas_blobs.upstream_project_id
              END,
              upstream_file_id = CASE
                WHEN excluded.upstream_source IN ('modrinth', 'curseforge')
                  AND (cas_blobs.upstream_source IS NULL
                       OR cas_blobs.upstream_source NOT IN ('modrinth', 'curseforge')
                       OR excluded.upstream_project_id IS NOT NULL)
                THEN COALESCE(
                    excluded.upstream_file_id,
                    CASE
                      WHEN cas_blobs.upstream_source = excluded.upstream_source
                        AND cas_blobs.upstream_project_id = excluded.upstream_project_id
                      THEN cas_blobs.upstream_file_id
                      ELSE NULL
                    END
                )
                WHEN cas_blobs.upstream_source IS NULL
                THEN excluded.upstream_file_id
                ELSE cas_blobs.upstream_file_id
              END,
              created_at = excluded.created_at",
        )
        .bind(&blob.sha256)
        .bind(&blob.sha1)
        .bind(blob.murmur2_fingerprint)
        .bind(blob.file_size)
        .bind(&blob.resource_type)
        .bind(&blob.mod_id)
        .bind(&blob.mod_name)
        .bind(&blob.mod_version)
        .bind(&blob.loader_flags)
        .bind(&blob.provided_mod_ids_json)
        .bind(&blob.mixin_configs_json)
        .bind(blob.max_class_major)
        .bind(&blob.icon_sha1)
        .bind(&blob.upstream_source)
        .bind(&blob.upstream_project_id)
        .bind(&blob.upstream_file_id)
        .bind(blob.created_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        if let Some(job_id) = pin_job_id {
            sqlx::query(
                "INSERT OR IGNORE INTO install_job_blob_refs (job_id, blob_sha256) VALUES (?, ?)",
            )
            .bind(job_id)
            .bind(&blob.sha256)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    /// Atomically verifies a local CAS fast-path hit still exists in `cas_blobs`, enriches missing
    /// authoritative platform provenance & `cas_blob_uris`, and pins `install_job_blob_refs`
    /// inside a single `BEGIN IMMEDIATE` transaction (preventing FK races with concurrent GC).
    #[allow(clippy::too_many_arguments)]
    pub async fn enrich_cas_blob_provenance_and_pin(
        &self,
        sha256: &str,
        upstream_source: Option<&str>,
        upstream_project_id: Option<&str>,
        upstream_file_id: Option<&str>,
        uris: &[String],
        pin_job_id: Option<&str>,
        now_ms: i64,
    ) -> AppResult<Option<CasBlobRow>> {
        let mut tx = self.begin_immediate().await?;
        let existing_opt = sqlx::query(
            "SELECT sha256, sha1, murmur2_fingerprint, file_size, resource_type,
                    mod_id, mod_name, mod_version, loader_flags, provided_mod_ids_json,
                    mixin_configs_json, max_class_major, icon_sha1,
                    upstream_source, upstream_project_id, upstream_file_id, created_at
             FROM cas_blobs WHERE sha256 = ?",
        )
        .bind(sha256)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        let Some(existing_raw) = existing_opt else {
            return Ok(None);
        };
        let mut row = row_to_cas_blob(existing_raw);

        if let Some(src) = upstream_source
            && matches!(src, "modrinth" | "curseforge")
            && (row.upstream_project_id.is_none()
                || !matches!(
                    row.upstream_source.as_deref(),
                    Some("modrinth" | "curseforge")
                ))
            && upstream_project_id.is_some()
        {
            sqlx::query(
                "UPDATE cas_blobs
                 SET upstream_source = ?,
                     upstream_project_id = ?,
                     upstream_file_id = COALESCE(?, upstream_file_id),
                     created_at = ?
                 WHERE sha256 = ?",
            )
            .bind(src)
            .bind(upstream_project_id)
            .bind(upstream_file_id)
            .bind(now_ms)
            .bind(sha256)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

            row.upstream_source = Some(src.to_string());
            row.upstream_project_id = upstream_project_id.map(ToString::to_string);
            if let Some(fid) = upstream_file_id {
                row.upstream_file_id = Some(fid.to_string());
            }
            row.created_at = now_ms;
        } else if let Some(fid) = upstream_file_id
            && row.upstream_file_id.is_none()
            && row.upstream_source.as_deref() == upstream_source
            && row.upstream_project_id.as_deref() == upstream_project_id
        {
            sqlx::query(
                "UPDATE cas_blobs SET upstream_file_id = ?, created_at = ? WHERE sha256 = ?",
            )
            .bind(fid)
            .bind(now_ms)
            .bind(sha256)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
            row.upstream_file_id = Some(fid.to_string());
            row.created_at = now_ms;
        }

        for uri in uris {
            if !uri.trim().is_empty() {
                sqlx::query(
                    "INSERT INTO cas_blob_uris (uri, blob_sha256, created_at)
                     VALUES (?, ?, ?)
                     ON CONFLICT(uri) DO UPDATE SET
                      blob_sha256 = excluded.blob_sha256,
                      created_at = excluded.created_at",
                )
                .bind(uri)
                .bind(sha256)
                .bind(now_ms)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
            }
        }

        if let Some(job_id) = pin_job_id {
            sqlx::query(
                "INSERT OR IGNORE INTO install_job_blob_refs (job_id, blob_sha256) VALUES (?, ?)",
            )
            .bind(job_id)
            .bind(sha256)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(Some(row))
    }

    pub async fn get_cas_blob(&self, sha256: &str) -> AppResult<Option<CasBlobRow>> {
        let row = sqlx::query(
            "SELECT sha256, sha1, murmur2_fingerprint, file_size, resource_type,
                    mod_id, mod_name, mod_version, loader_flags, provided_mod_ids_json,
                    mixin_configs_json, max_class_major, icon_sha1,
                    upstream_source, upstream_project_id, upstream_file_id, created_at
             FROM cas_blobs WHERE sha256 = ?",
        )
        .bind(sha256)
        .fetch_optional(self.pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(row.map(row_to_cas_blob))
    }

    pub async fn find_cas_blob_by_sha1(&self, sha1: &str) -> AppResult<Option<CasBlobRow>> {
        let row = sqlx::query(
            "SELECT sha256, sha1, murmur2_fingerprint, file_size, resource_type,
                    mod_id, mod_name, mod_version, loader_flags, provided_mod_ids_json,
                    mixin_configs_json, max_class_major, icon_sha1,
                    upstream_source, upstream_project_id, upstream_file_id, created_at
             FROM cas_blobs WHERE sha1 = ? LIMIT 1",
        )
        .bind(sha1)
        .fetch_optional(self.pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(row.map(row_to_cas_blob))
    }

    pub async fn find_cas_blob_by_murmur2(
        &self,
        fingerprint: i64,
        file_size: i64,
    ) -> AppResult<Option<CasBlobRow>> {
        let row = sqlx::query(
            "SELECT sha256, sha1, murmur2_fingerprint, file_size, resource_type,
                    mod_id, mod_name, mod_version, loader_flags, provided_mod_ids_json,
                    mixin_configs_json, max_class_major, icon_sha1,
                    upstream_source, upstream_project_id, upstream_file_id, created_at
             FROM cas_blobs WHERE murmur2_fingerprint = ? AND file_size = ? LIMIT 1",
        )
        .bind(fingerprint)
        .bind(file_size)
        .fetch_optional(self.pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(row.map(row_to_cas_blob))
    }

    pub async fn find_cas_blob_by_uri(&self, uri: &str) -> AppResult<Option<CasBlobRow>> {
        let row = sqlx::query(
            "SELECT cb.sha256, cb.sha1, cb.murmur2_fingerprint, cb.file_size, cb.resource_type,
                    cb.mod_id, cb.mod_name, cb.mod_version, cb.loader_flags,
                    cb.provided_mod_ids_json, cb.mixin_configs_json, cb.max_class_major,
                    cb.icon_sha1, cb.upstream_source, cb.upstream_project_id,
                    cb.upstream_file_id, cb.created_at
             FROM cas_blob_uris u
             JOIN cas_blobs cb ON cb.sha256 = u.blob_sha256
             WHERE u.uri = ? LIMIT 1",
        )
        .bind(uri)
        .fetch_optional(self.pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(row.map(row_to_cas_blob))
    }

    pub async fn upsert_cas_blob_uri(
        &self,
        uri: &str,
        blob_sha256: &str,
        created_at: i64,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "INSERT INTO cas_blob_uris (uri, blob_sha256, created_at)
             VALUES (?, ?, ?)
             ON CONFLICT(uri) DO UPDATE SET
              blob_sha256 = excluded.blob_sha256,
              created_at = excluded.created_at",
        )
        .bind(uri)
        .bind(blob_sha256)
        .bind(created_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn get_cas_storage_stats(&self) -> AppResult<CasStorageStatsRow> {
        let row = sqlx::query(
            "SELECT
                (SELECT COUNT(*) FROM cas_blobs) AS unique_blobs,
                (SELECT COALESCE(SUM(file_size), 0) FROM cas_blobs) AS physical_bytes,
                (SELECT COUNT(*) FROM instance_files) AS instance_links_count,
                (SELECT COALESCE(SUM(cb.file_size), 0)
                 FROM instance_files f JOIN cas_blobs cb ON cb.sha256 = f.blob_sha256) AS logical_instance_bytes,
                (SELECT COUNT(*) FROM instance_files WHERE link_mode = 'hardlink') AS hardlinked_files_count,
                (SELECT COUNT(*) FROM instance_files WHERE link_mode != 'hardlink') AS copied_files_count,
                (SELECT COALESCE(SUM(CASE WHEN sub.hl_cnt > 1 THEN (sub.hl_cnt - 1) * sub.file_size ELSE 0 END), 0)
                 FROM (
                    SELECT cb.file_size AS file_size, COUNT(*) AS hl_cnt
                    FROM instance_files f
                    JOIN cas_blobs cb ON cb.sha256 = f.blob_sha256
                    WHERE f.link_mode = 'hardlink'
                    GROUP BY f.blob_sha256
                 ) sub) AS saved_bytes,
                (SELECT COUNT(*) FROM cas_blobs cb
                 WHERE NOT EXISTS (SELECT 1 FROM instance_files f WHERE f.blob_sha256 = cb.sha256)
                   AND NOT EXISTS (SELECT 1 FROM snapshot_blob_refs s WHERE s.blob_sha256 = cb.sha256)
                   AND NOT EXISTS (SELECT 1 FROM install_job_blob_refs j WHERE j.blob_sha256 = cb.sha256)
                   AND NOT EXISTS (SELECT 1 FROM pending_instance_mutations p WHERE instr(p.mutation_json, cb.sha256) > 0)
                ) AS unreferenced_blobs_count,
                (SELECT COALESCE(SUM(cb.file_size), 0) FROM cas_blobs cb
                 WHERE NOT EXISTS (SELECT 1 FROM instance_files f WHERE f.blob_sha256 = cb.sha256)
                   AND NOT EXISTS (SELECT 1 FROM snapshot_blob_refs s WHERE s.blob_sha256 = cb.sha256)
                   AND NOT EXISTS (SELECT 1 FROM install_job_blob_refs j WHERE j.blob_sha256 = cb.sha256)
                   AND NOT EXISTS (SELECT 1 FROM pending_instance_mutations p WHERE instr(p.mutation_json, cb.sha256) > 0)
                ) AS unreferenced_bytes",
        )
        .fetch_one(self.pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(CasStorageStatsRow {
            unique_blobs: row.get("unique_blobs"),
            physical_bytes: row.get("physical_bytes"),
            instance_links_count: row.get("instance_links_count"),
            logical_instance_bytes: row.get("logical_instance_bytes"),
            hardlinked_files_count: row.get("hardlinked_files_count"),
            copied_files_count: row.get("copied_files_count"),
            saved_bytes: row.get("saved_bytes"),
            unreferenced_blobs_count: row.get("unreferenced_blobs_count"),
            unreferenced_bytes: row.get("unreferenced_bytes"),
        })
    }

    pub async fn list_unreferenced_blobs(
        &self,
        max_created_at_ms: i64,
    ) -> AppResult<Vec<(String, i64)>> {
        let rows = sqlx::query(
            "SELECT cb.sha256, cb.file_size
             FROM cas_blobs cb
             WHERE cb.created_at <= ?
               AND NOT EXISTS (SELECT 1 FROM instance_files f WHERE f.blob_sha256 = cb.sha256)
               AND NOT EXISTS (SELECT 1 FROM snapshot_blob_refs s WHERE s.blob_sha256 = cb.sha256)
               AND NOT EXISTS (SELECT 1 FROM install_job_blob_refs j WHERE j.blob_sha256 = cb.sha256)
               AND NOT EXISTS (SELECT 1 FROM pending_instance_mutations p WHERE instr(p.mutation_json, cb.sha256) > 0)",
        )
        .bind(max_created_at_ms)
        .fetch_all(self.pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| (r.get("sha256"), r.get("file_size")))
            .collect())
    }

    pub async fn list_referenced_icon_sha1s(&self) -> AppResult<HashSet<String>> {
        let rows = sqlx::query(
            "SELECT DISTINCT icon_sha1 FROM cas_blobs WHERE icon_sha1 IS NOT NULL AND icon_sha1 != ''",
        )
        .fetch_all(self.pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(rows.into_iter().map(|r| r.get("icon_sha1")).collect())
    }

    pub async fn delete_cas_blob_if_unreferenced(&self, sha256: &str) -> AppResult<bool> {
        let mut tx = self.begin_immediate().await?;
        let res = sqlx::query(
            "DELETE FROM cas_blobs
             WHERE sha256 = ?
               AND NOT EXISTS (SELECT 1 FROM instance_files f WHERE f.blob_sha256 = cas_blobs.sha256)
               AND NOT EXISTS (SELECT 1 FROM snapshot_blob_refs s WHERE s.blob_sha256 = cas_blobs.sha256)
               AND NOT EXISTS (SELECT 1 FROM install_job_blob_refs j WHERE j.blob_sha256 = cas_blobs.sha256)
               AND NOT EXISTS (SELECT 1 FROM pending_instance_mutations p WHERE instr(p.mutation_json, cas_blobs.sha256) > 0)",
        )
        .bind(sha256)
        .execute(&mut *tx)
        .await;

        match res {
            Ok(done) => {
                tx.commit()
                    .await
                    .map_err(|e| AppError::Database(e.to_string()))?;
                Ok(done.rows_affected() > 0)
            }
            Err(err) => {
                let msg = err.to_string();
                if msg.contains("FOREIGN KEY") || msg.contains("CONSTRAINT") {
                    let _ = tx.rollback().await;
                    Ok(false)
                } else {
                    Err(AppError::Database(msg))
                }
            }
        }
    }
}

pub(super) fn row_to_cas_blob(r: sqlx::sqlite::SqliteRow) -> CasBlobRow {
    CasBlobRow {
        sha256: r.get("sha256"),
        sha1: r.get("sha1"),
        murmur2_fingerprint: r.get("murmur2_fingerprint"),
        file_size: r.get("file_size"),
        resource_type: r.get("resource_type"),
        mod_id: r.get("mod_id"),
        mod_name: r.get("mod_name"),
        mod_version: r.get("mod_version"),
        loader_flags: r.get("loader_flags"),
        provided_mod_ids_json: r.get("provided_mod_ids_json"),
        mixin_configs_json: r.get("mixin_configs_json"),
        max_class_major: r.get("max_class_major"),
        icon_sha1: r.get("icon_sha1"),
        upstream_source: r.get("upstream_source"),
        upstream_project_id: r.get("upstream_project_id"),
        upstream_file_id: r.get("upstream_file_id"),
        created_at: r.get("created_at"),
    }
}
