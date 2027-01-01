pub mod auth_dao;
pub mod backup;
pub mod instance_dao;
pub mod java_dao;
pub mod modplatform_dao;
pub mod storage_dao;

pub use auth_dao::{AccountRow, YggdrasilServerRow};
pub use instance_dao::{InstanceComponentRow, InstanceRow, RunningProcessRow};
pub use java_dao::JavaRuntimeCacheRow;
pub use modplatform_dao::{InstallJobRow, OverrideBaselineRow};
pub use storage_dao::{
    CasBlobRow, CasStorageStatsRow, FsFileCacheRow, InstanceContentJoinedRow, InstanceFileRow,
    InstanceSaveCacheRow, InstanceSnapshotLightSummaryRow, InstanceSnapshotRow,
    InstanceSnapshotSummaryRow, PendingMutationRow,
};

use std::path::Path;
use std::time::Duration;

use core_types::{AppError, AppResult, unix_timestamp_ms};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, Sqlite, SqlitePool, Transaction};
use tracing::info;

use crate::backup::backup_before_migration;

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Dual-pool WAL SQLite handle:
/// - `write_pool` (`max_connections = 1`): serializes `BEGIN IMMEDIATE` writers cleanly in Tokio's
///   async semaphore with zero C-level `sqlite3_busy_timeout` thread-sleep jitter.
/// - `read_pool` (`max_connections = 6`, `read_only = true`): serves concurrent UI `SELECT`s with
///   zero blocking behind background CAS ingestion, icon backfill, or modpack updates.
#[derive(Debug, Clone)]
pub struct Database {
    write_pool: SqlitePool,
    read_pool: SqlitePool,
}

#[derive(Debug, Clone)]
pub struct DatabaseHealth {
    pub journal_mode: String,
    pub foreign_keys_enabled: bool,
    pub table_count: u32,
    pub recovered_interrupted_jobs: u32,
}

impl Database {
    /// Connects to SQLite with split Read/Write WAL pools + `foreign_keys = ON` + 30s `busy_timeout`,
    /// creates a pre-migration hot backup when pending migrations exist, runs migrations,
    /// and reconciles interrupted `install_jobs` left behind by unexpected crashes.
    pub async fn connect_and_migrate(db_file: &Path, backups_dir: &Path) -> AppResult<Self> {
        let is_in_memory = db_file.as_os_str() == ":memory:";
        let existed_non_empty =
            !is_in_memory && db_file.metadata().map(|m| m.len() > 0).unwrap_or(false);

        let write_options = SqliteConnectOptions::new()
            .filename(db_file)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(30))
            .pragma("cache_size", "-16384")
            .pragma("mmap_size", "67108864")
            .pragma("temp_store", "MEMORY")
            .pragma("journal_size_limit", "67108864")
            .statement_cache_capacity(256)
            .optimize_on_close(true, None);

        let write_pool = SqlitePoolOptions::new()
            .max_connections(1)
            .min_connections(1)
            .connect_with(write_options)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        if existed_non_empty && has_pending_migrations(&write_pool).await? {
            backup_before_migration(&write_pool, db_file, backups_dir).await?;
        }

        MIGRATOR
            .run(&write_pool)
            .await
            .map_err(|e| AppError::Database(format!("migration failed: {e}")))?;

        let read_pool = if is_in_memory {
            write_pool.clone()
        } else {
            let read_options = SqliteConnectOptions::new()
                .filename(db_file)
                .read_only(true)
                .busy_timeout(Duration::from_secs(30))
                .pragma("cache_size", "-8192")
                .pragma("mmap_size", "67108864")
                .pragma("temp_store", "MEMORY")
                .statement_cache_capacity(256);

            SqlitePoolOptions::new()
                .max_connections(6)
                .connect_with(read_options)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?
        };

        let db = Self {
            write_pool,
            read_pool,
        };
        let recovered = db.recover_interrupted_jobs().await?;
        if recovered > 0 {
            info!(
                recovered,
                "Reconciled interrupted install_jobs from prior crash"
            );
        }

        Ok(db)
    }

    /// Starts a `BEGIN IMMEDIATE` write transaction on the serialized `write_pool` (`max = 1`),
    /// preventing WAL read-to-write lock-upgrade `SQLITE_BUSY` stalls while leaving `read_pool` free.
    pub async fn begin_immediate(&self) -> AppResult<Transaction<'_, Sqlite>> {
        self.write_pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|e| AppError::Database(e.to_string()))
    }

    /// Dedicated concurrent read-only WAL pool (`max_connections = 6`).
    #[inline]
    pub fn read_pool(&self) -> &SqlitePool {
        &self.read_pool
    }

    /// Dedicated serialized write pool (`max_connections = 1`).
    #[inline]
    pub fn write_pool(&self) -> &SqlitePool {
        &self.write_pool
    }

    /// Returns the primary read-write pool (retained for integration tests executing raw SQL).
    #[inline]
    pub fn pool(&self) -> &SqlitePool {
        &self.write_pool
    }

    /// Closes both reader and writer SQLite connection pools cleanly (releasing OS file handles).
    pub async fn close(&self) {
        self.read_pool.close().await;
        self.write_pool.close().await;
    }

    /// Startup self-healing: transitions stale `running`/`canceling` `install_jobs`
    /// and orphaned `instances.install_stage = 'installing'` rows to `interrupted`,
    /// releases transient `install_job_blob_refs` so crashed jobs never permanently block CAS GC,
    /// and prunes finished `install_jobs` older than 7 days to prevent unbounded table growth.
    pub async fn recover_interrupted_jobs(&self) -> AppResult<u32> {
        const TERMINAL_JOB_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;

        let mut tx = self.begin_immediate().await?;
        let now = unix_timestamp_ms() as i64;
        let res = sqlx::query(
            "UPDATE install_jobs SET state = 'interrupted', updated_at = ? WHERE state IN ('running', 'canceling')",
        )
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        sqlx::query("DELETE FROM install_job_blob_refs")
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        let cutoff = now.saturating_sub(TERMINAL_JOB_RETENTION_MS);
        sqlx::query(
            "DELETE FROM install_jobs
             WHERE state IN ('completed', 'failed', 'canceled', 'interrupted')
               AND updated_at > 0 AND updated_at < ?",
        )
        .bind(cutoff)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        sqlx::query(
            "UPDATE instances SET install_stage = 'interrupted' WHERE install_stage = 'installing'",
        )
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        sqlx::query(
            "UPDATE instances SET install_stage = 'pending_runtime' WHERE install_stage = 'updating'",
        )
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(res.rows_affected() as u32)
    }

    pub async fn health_check(&self) -> AppResult<DatabaseHealth> {
        let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode;")
            .fetch_one(&self.write_pool)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        let fk: i64 = sqlx::query_scalar("PRAGMA foreign_keys;")
            .fetch_one(&self.write_pool)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        let table_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations'",
        )
        .fetch_one(&self.read_pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        let interrupted: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM install_jobs WHERE state = 'interrupted'")
                .fetch_one(&self.read_pool)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(DatabaseHealth {
            journal_mode,
            foreign_keys_enabled: fk != 0,
            table_count: table_count as u32,
            recovered_interrupted_jobs: interrupted as u32,
        })
    }

    /// Reads a JSON-serialized setting value from `app_settings` via `read_pool`.
    pub async fn get_setting<T: DeserializeOwned>(&self, key: &str) -> AppResult<Option<T>> {
        let row = sqlx::query("SELECT value_json FROM app_settings WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.read_pool)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        match row {
            Some(r) => {
                let raw: String = r.get("value_json");
                let val = serde_json::from_str(&raw)?;
                Ok(Some(val))
            }
            None => Ok(None),
        }
    }

    /// Atomically upserts a JSON-serialized setting into `app_settings` using `BEGIN IMMEDIATE`.
    pub async fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> AppResult<()> {
        let payload = serde_json::to_string(value)?;
        let now = unix_timestamp_ms() as i64;
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "INSERT INTO app_settings (key, value_json, updated_at) VALUES (?, ?, ?)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
        )
        .bind(key)
        .bind(payload)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }
}

async fn has_pending_migrations(pool: &SqlitePool) -> AppResult<bool> {
    let table_exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| AppError::Database(e.to_string()))?;

    if table_exists == 0 {
        return Ok(true);
    }

    let applied_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1")
            .fetch_one(pool)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

    Ok((applied_count as usize) < MIGRATOR.migrations.len())
}
