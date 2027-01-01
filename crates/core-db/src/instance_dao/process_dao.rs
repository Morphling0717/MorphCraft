use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Database;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunningProcessRow {
    pub pid: i64,
    pub os_start_time_sec: i64,
    pub instance_id: String,
    pub started_at: i64,
    pub last_accounted_at: i64,
    pub latest_log_path: Option<String>,
    pub post_exit_hook: Option<String>,
}

impl Database {
    pub async fn record_running_process(&self, proc_row: &RunningProcessRow) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "INSERT OR REPLACE INTO running_processes
             (pid, os_start_time_sec, instance_id, started_at, last_accounted_at, latest_log_path, post_exit_hook)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(proc_row.pid)
        .bind(proc_row.os_start_time_sec)
        .bind(&proc_row.instance_id)
        .bind(proc_row.started_at)
        .bind(proc_row.last_accounted_at)
        .bind(&proc_row.latest_log_path)
        .bind(&proc_row.post_exit_hook)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn list_running_processes(&self) -> AppResult<Vec<RunningProcessRow>> {
        let rows = sqlx::query(
            "SELECT pid, os_start_time_sec, instance_id, started_at, last_accounted_at, latest_log_path, post_exit_hook
             FROM running_processes",
        )
        .fetch_all(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| RunningProcessRow {
                pid: r.get("pid"),
                os_start_time_sec: r.get("os_start_time_sec"),
                instance_id: r.get("instance_id"),
                started_at: r.get("started_at"),
                last_accounted_at: r.get("last_accounted_at"),
                latest_log_path: r.get("latest_log_path"),
                post_exit_hook: r.get("post_exit_hook"),
            })
            .collect())
    }

    pub async fn update_running_process_accounted(
        &self,
        pid: i64,
        os_start_time_sec: i64,
        last_accounted_at: i64,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "UPDATE running_processes SET last_accounted_at = ?
             WHERE pid = ? AND os_start_time_sec = ?",
        )
        .bind(last_accounted_at)
        .bind(pid)
        .bind(os_start_time_sec)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn delete_running_process(&self, pid: i64, os_start_time_sec: i64) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("DELETE FROM running_processes WHERE pid = ? AND os_start_time_sec = ?")
            .bind(pid)
            .bind(os_start_time_sec)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }
}
