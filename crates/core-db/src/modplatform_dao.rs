use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Database;

/// Baseline hash record for a modpack override file (`config/`, `kubejs/`, `options.txt`, etc.),
/// enabling true 3-way lossless in-place merging (`Base vs Local vs New`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverrideBaselineRow {
    pub instance_id: String,
    pub relative_path: String,
    pub pack_version_id: String,
    pub baseline_sha256: String,
    pub file_size: i64,
    pub updated_at: i64,
}

/// Persistent long-running install / modpack upgrade job record whose `install_job_blob_refs`
/// rows natively pin in-flight CAS blobs against concurrent GC via `ON DELETE RESTRICT`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallJobRow {
    pub id: String,
    pub instance_id: Option<String>,
    pub job_kind: String,
    pub state: String,
    pub rollback_snapshot_id: Option<String>,
    pub payload_json: String,
    pub updated_at: i64,
}

impl Database {
    pub async fn list_override_baselines(
        &self,
        instance_id: &str,
    ) -> AppResult<Vec<OverrideBaselineRow>> {
        let rows = sqlx::query(
            "SELECT instance_id, relative_path, pack_version_id, baseline_sha256, file_size, updated_at
             FROM instance_override_baselines
             WHERE instance_id = ?
             ORDER BY relative_path ASC",
        )
        .bind(instance_id)
        .fetch_all(self.pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| OverrideBaselineRow {
                instance_id: r.get("instance_id"),
                relative_path: r.get("relative_path"),
                pack_version_id: r.get("pack_version_id"),
                baseline_sha256: r.get("baseline_sha256"),
                file_size: r.get("file_size"),
                updated_at: r.get("updated_at"),
            })
            .collect())
    }

    pub async fn replace_override_baselines(
        &self,
        instance_id: &str,
        rows: &[OverrideBaselineRow],
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("DELETE FROM instance_override_baselines WHERE instance_id = ?")
            .bind(instance_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        for row in rows {
            sqlx::query(
                "INSERT INTO instance_override_baselines
                 (instance_id, relative_path, pack_version_id, baseline_sha256, file_size, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(&row.instance_id)
            .bind(&row.relative_path)
            .bind(&row.pack_version_id)
            .bind(&row.baseline_sha256)
            .bind(row.file_size)
            .bind(row.updated_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn upsert_override_baseline(&self, row: &OverrideBaselineRow) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "INSERT INTO instance_override_baselines
             (instance_id, relative_path, pack_version_id, baseline_sha256, file_size, updated_at)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(instance_id, relative_path) DO UPDATE SET
              pack_version_id = excluded.pack_version_id,
              baseline_sha256 = excluded.baseline_sha256,
              file_size = excluded.file_size,
              updated_at = excluded.updated_at",
        )
        .bind(&row.instance_id)
        .bind(&row.relative_path)
        .bind(&row.pack_version_id)
        .bind(&row.baseline_sha256)
        .bind(row.file_size)
        .bind(row.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn delete_override_baseline(
        &self,
        instance_id: &str,
        relative_path: &str,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "DELETE FROM instance_override_baselines WHERE instance_id = ? AND relative_path = ?",
        )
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

    pub async fn create_install_job(&self, row: &InstallJobRow) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "INSERT INTO install_jobs
             (id, instance_id, job_kind, state, rollback_snapshot_id, payload_json, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&row.id)
        .bind(&row.instance_id)
        .bind(&row.job_kind)
        .bind(&row.state)
        .bind(&row.rollback_snapshot_id)
        .bind(&row.payload_json)
        .bind(row.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn set_install_job_rollback_snapshot(
        &self,
        job_id: &str,
        snapshot_id: &str,
        updated_at: i64,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "UPDATE install_jobs SET rollback_snapshot_id = ?, updated_at = ? WHERE id = ?",
        )
        .bind(snapshot_id)
        .bind(updated_at)
        .bind(job_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    /// Pins a CAS blob to an in-flight `install_jobs` entry so concurrent GC cannot reclaim it
    /// before `instance_files` links are materialized (`ON DELETE RESTRICT`).
    pub async fn pin_job_blob_ref(&self, job_id: &str, blob_sha256: &str) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "INSERT OR IGNORE INTO install_job_blob_refs (job_id, blob_sha256) VALUES (?, ?)",
        )
        .bind(job_id)
        .bind(blob_sha256)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    /// Marks an install job completed and releases its transient `install_job_blob_refs` pins.
    pub async fn complete_install_job(&self, job_id: &str, updated_at: i64) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("DELETE FROM install_job_blob_refs WHERE job_id = ?")
            .bind(job_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        sqlx::query("UPDATE install_jobs SET state = 'completed', updated_at = ? WHERE id = ?")
            .bind(updated_at)
            .bind(job_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    /// Marks an install job failed or canceled and releases its transient `install_job_blob_refs`.
    pub async fn fail_install_job(
        &self,
        job_id: &str,
        state: &str,
        payload_json: &str,
        updated_at: i64,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("DELETE FROM install_job_blob_refs WHERE job_id = ?")
            .bind(job_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        sqlx::query(
            "UPDATE install_jobs SET state = ?, payload_json = ?, updated_at = ? WHERE id = ?",
        )
        .bind(state)
        .bind(payload_json)
        .bind(updated_at)
        .bind(job_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    /// Returns `true` if any `install_jobs` entry is currently in `running` or `canceling` state.
    pub async fn has_running_install_jobs(&self) -> AppResult<bool> {
        let exists: i64 = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM install_jobs WHERE state IN ('running', 'canceling'))",
        )
        .fetch_one(self.pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(exists != 0)
    }
}
