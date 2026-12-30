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
    InstanceSnapshotRow, InstanceSnapshotSummaryRow, PendingMutationRow,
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

#[derive(Debug, Clone)]
pub struct Database {
    pool: SqlitePool,
}

#[derive(Debug, Clone)]
pub struct DatabaseHealth {
    pub journal_mode: String,
    pub foreign_keys_enabled: bool,
    pub table_count: u32,
    pub recovered_interrupted_jobs: u32,
}

impl Database {
    /// Connects to SQLite with WAL + `foreign_keys = ON` + 30s `busy_timeout`,
    /// creates a pre-migration hot backup when pending migrations exist, runs migrations,
    /// and reconciles interrupted `install_jobs` left behind by unexpected crashes.
    pub async fn connect_and_migrate(db_file: &Path, backups_dir: &Path) -> AppResult<Self> {
        let existed_non_empty = db_file.metadata().map(|m| m.len() > 0).unwrap_or(false);

        let options = SqliteConnectOptions::new()
            .filename(db_file)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(30))
            .optimize_on_close(true, None);

        let pool = SqlitePoolOptions::new()
            .max_connections(10)
            .connect_with(options)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        if existed_non_empty && has_pending_migrations(&pool).await? {
            backup_before_migration(&pool, db_file, backups_dir).await?;
        }

        MIGRATOR
            .run(&pool)
            .await
            .map_err(|e| AppError::Database(format!("migration failed: {e}")))?;

        let db = Self { pool };
        let recovered = db.recover_interrupted_jobs().await?;
        if recovered > 0 {
            info!(
                recovered,
                "Reconciled interrupted install_jobs from prior crash"
            );
        }

        Ok(db)
    }

    /// Starts a `BEGIN IMMEDIATE` write transaction to prevent WAL read-to-write lock-upgrade
    /// instant `SQLITE_BUSY` failures that bypass `busy_timeout`.
    pub async fn begin_immediate(&self) -> AppResult<Transaction<'_, Sqlite>> {
        self.pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|e| AppError::Database(e.to_string()))
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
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
            .fetch_one(&self.pool)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        let fk: i64 = sqlx::query_scalar("PRAGMA foreign_keys;")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        let table_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations'",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        let interrupted: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM install_jobs WHERE state = 'interrupted'")
                .fetch_one(&self.pool)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(DatabaseHealth {
            journal_mode,
            foreign_keys_enabled: fk != 0,
            table_count: table_count as u32,
            recovered_interrupted_jobs: interrupted as u32,
        })
    }

    /// Reads a JSON-serialized setting value from `app_settings`.
    pub async fn get_setting<T: DeserializeOwned>(&self, key: &str) -> AppResult<Option<T>> {
        let row = sqlx::query("SELECT value_json FROM app_settings WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.pool)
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
