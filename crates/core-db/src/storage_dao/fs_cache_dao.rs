use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Database;

/// Fast Inode stat cache (`fs_file_cache`, strictly NO `ctime`!).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FsFileCacheRow {
    pub instance_id: String,
    pub relative_path: String,
    pub dev_id: i64,
    pub ino: i64,
    pub file_size: i64,
    pub mtime_ms: i64,
    pub blob_sha256: Option<String>,
    pub detected_ext: Option<String>,
    pub parse_error: Option<String>,
    pub updated_at: i64,
}

impl Database {
    pub async fn list_fs_cache_for_instance(
        &self,
        instance_id: &str,
    ) -> AppResult<Vec<FsFileCacheRow>> {
        let rows = sqlx::query(
            "SELECT instance_id, relative_path, dev_id, ino, file_size, mtime_ms,
                    blob_sha256, detected_ext, parse_error, updated_at
             FROM fs_file_cache WHERE instance_id = ?",
        )
        .bind(instance_id)
        .fetch_all(self.pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(rows.into_iter().map(row_to_fs_cache).collect())
    }

    pub async fn find_fs_cache_by_dev_ino(
        &self,
        dev_id: i64,
        ino: i64,
    ) -> AppResult<Option<FsFileCacheRow>> {
        if dev_id == 0 || ino == 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT instance_id, relative_path, dev_id, ino, file_size, mtime_ms,
                    blob_sha256, detected_ext, parse_error, updated_at
             FROM fs_file_cache
             WHERE dev_id = ? AND ino = ? AND ino != 0
             ORDER BY updated_at DESC LIMIT 1",
        )
        .bind(dev_id)
        .bind(ino)
        .fetch_optional(self.pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(row.map(row_to_fs_cache))
    }

    pub async fn upsert_fs_cache_entry(&self, row: &FsFileCacheRow) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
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
        .bind(&row.instance_id)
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
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn delete_fs_cache_entry(
        &self,
        instance_id: &str,
        relative_path: &str,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("DELETE FROM fs_file_cache WHERE instance_id = ? AND relative_path = ?")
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

    pub async fn replace_fs_cache_for_instance(
        &self,
        instance_id: &str,
        rows: &[FsFileCacheRow],
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("DELETE FROM fs_file_cache WHERE instance_id = ?")
            .bind(instance_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        for row in rows {
            sqlx::query(
                "INSERT INTO fs_file_cache
                 (instance_id, relative_path, dev_id, ino, file_size, mtime_ms,
                  blob_sha256, detected_ext, parse_error, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&row.instance_id)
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

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }
}

pub(super) fn row_to_fs_cache(r: sqlx::sqlite::SqliteRow) -> FsFileCacheRow {
    FsFileCacheRow {
        instance_id: r.get("instance_id"),
        relative_path: r.get("relative_path"),
        dev_id: r.get("dev_id"),
        ino: r.get("ino"),
        file_size: r.get("file_size"),
        mtime_ms: r.get("mtime_ms"),
        blob_sha256: r.get("blob_sha256"),
        detected_ext: r.get("detected_ext"),
        parse_error: r.get("parse_error"),
        updated_at: r.get("updated_at"),
    }
}
