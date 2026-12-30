use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Database;
use crate::storage_dao::instance_file_dao::clear_peer_sync_fingerprint_tx;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingMutationRow {
    pub id: i64,
    pub instance_id: String,
    pub mutation_json: String,
    pub created_at: i64,
}

impl Database {
    pub async fn enqueue_pending_mutation(
        &self,
        instance_id: &str,
        mutation_json: &str,
        created_at: i64,
    ) -> AppResult<i64> {
        self.apply_coalesced_pending_mutation(instance_id, &[], Some(mutation_json), created_at)
            .await
    }

    pub async fn apply_coalesced_pending_mutation(
        &self,
        instance_id: &str,
        delete_ids: &[i64],
        insert_json: Option<&str>,
        created_at: i64,
    ) -> AppResult<i64> {
        let mut tx = self.begin_immediate().await?;
        for &del_id in delete_ids {
            sqlx::query("DELETE FROM pending_instance_mutations WHERE instance_id = ? AND id = ?")
                .bind(instance_id)
                .bind(del_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
        }
        let inserted_id = if let Some(json) = insert_json {
            let res = sqlx::query(
                "INSERT INTO pending_instance_mutations (instance_id, mutation_json, created_at)
                 VALUES (?, ?, ?)",
            )
            .bind(instance_id)
            .bind(json)
            .bind(created_at)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
            clear_peer_sync_fingerprint_tx(&mut tx, instance_id).await?;
            res.last_insert_rowid()
        } else {
            0
        };
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(inserted_id)
    }

    pub async fn list_pending_mutations(
        &self,
        instance_id: &str,
    ) -> AppResult<Vec<PendingMutationRow>> {
        let rows = sqlx::query(
            "SELECT id, instance_id, mutation_json, created_at
             FROM pending_instance_mutations
             WHERE instance_id = ?
             ORDER BY id ASC",
        )
        .bind(instance_id)
        .fetch_all(self.pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| PendingMutationRow {
                id: r.get("id"),
                instance_id: r.get("instance_id"),
                mutation_json: r.get("mutation_json"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    pub async fn list_all_pending_mutation_jsons(&self) -> AppResult<Vec<String>> {
        let rows = sqlx::query("SELECT mutation_json FROM pending_instance_mutations")
            .fetch_all(self.pool())
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(rows.into_iter().map(|r| r.get("mutation_json")).collect())
    }

    pub async fn delete_pending_mutation(
        &self,
        instance_id: &str,
        mutation_id: i64,
    ) -> AppResult<bool> {
        let mut tx = self.begin_immediate().await?;
        let res =
            sqlx::query("DELETE FROM pending_instance_mutations WHERE instance_id = ? AND id = ?")
                .bind(instance_id)
                .bind(mutation_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn clear_pending_mutations(&self, instance_id: &str) -> AppResult<u64> {
        let mut tx = self.begin_immediate().await?;
        let res = sqlx::query("DELETE FROM pending_instance_mutations WHERE instance_id = ?")
            .bind(instance_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(res.rows_affected())
    }

    pub async fn take_all_pending_mutations(
        &self,
        instance_id: &str,
    ) -> AppResult<Vec<PendingMutationRow>> {
        let mut tx = self.begin_immediate().await?;
        let rows = sqlx::query(
            "SELECT id, instance_id, mutation_json, created_at
             FROM pending_instance_mutations
             WHERE instance_id = ?
             ORDER BY id ASC",
        )
        .bind(instance_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        let list: Vec<PendingMutationRow> = rows
            .into_iter()
            .map(|r| PendingMutationRow {
                id: r.get("id"),
                instance_id: r.get("instance_id"),
                mutation_json: r.get("mutation_json"),
                created_at: r.get("created_at"),
            })
            .collect();

        if !list.is_empty() {
            sqlx::query("DELETE FROM pending_instance_mutations WHERE instance_id = ?")
                .bind(instance_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(list)
    }
}
