use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Database;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JavaRuntimeCacheRow {
    pub executable_path: String,
    pub file_size: i64,
    pub mtime_ms: i64,
    pub java_version: String,
    pub major_version: i64,
    pub arch: String,
    pub vendor: Option<String>,
    pub is_managed: bool,
    pub verified_at: i64,
}

impl Database {
    pub async fn list_cached_java_runtimes(&self) -> AppResult<Vec<JavaRuntimeCacheRow>> {
        let rows = sqlx::query(
            "SELECT executable_path, file_size, mtime_ms, java_version, major_version, arch, vendor, is_managed, verified_at
             FROM java_runtimes_cache
             ORDER BY is_managed DESC, major_version DESC, executable_path ASC",
        )
        .fetch_all(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| JavaRuntimeCacheRow {
                executable_path: r.get("executable_path"),
                file_size: r.get("file_size"),
                mtime_ms: r.get("mtime_ms"),
                java_version: r.get("java_version"),
                major_version: r.get("major_version"),
                arch: r.get("arch"),
                vendor: r.get("vendor"),
                is_managed: r.get::<i64, _>("is_managed") != 0,
                verified_at: r.get("verified_at"),
            })
            .collect())
    }

    pub async fn upsert_cached_java_runtimes(
        &self,
        items: &[JavaRuntimeCacheRow],
    ) -> AppResult<()> {
        if items.is_empty() {
            return Ok(());
        }
        let mut tx = self.begin_immediate().await?;
        for item in items {
            sqlx::query(
                "INSERT INTO java_runtimes_cache
                 (executable_path, file_size, mtime_ms, java_version, major_version, arch, vendor, is_managed, verified_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(executable_path) DO UPDATE SET
                   file_size = excluded.file_size,
                   mtime_ms = excluded.mtime_ms,
                   java_version = excluded.java_version,
                   major_version = excluded.major_version,
                   arch = excluded.arch,
                   vendor = excluded.vendor,
                   is_managed = excluded.is_managed,
                   verified_at = excluded.verified_at",
            )
            .bind(&item.executable_path)
            .bind(item.file_size)
            .bind(item.mtime_ms)
            .bind(&item.java_version)
            .bind(item.major_version)
            .bind(&item.arch)
            .bind(&item.vendor)
            .bind(i64::from(item.is_managed))
            .bind(item.verified_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn delete_cached_java_runtime(&self, executable_path: &str) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("DELETE FROM java_runtimes_cache WHERE executable_path = ?")
            .bind(executable_path)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }
}
