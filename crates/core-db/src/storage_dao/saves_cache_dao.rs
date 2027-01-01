use std::collections::HashSet;

use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Database;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceSaveCacheRow {
    pub instance_id: String,
    pub folder_name: String,
    pub level_dat_mtime_ms: i64,
    pub level_dat_size: i64,
    pub world_name: String,
    pub game_mode: Option<String>,
    pub difficulty: Option<String>,
    pub hardcore: bool,
    pub mc_version_name: Option<String>,
    pub last_played_ms: Option<i64>,
    pub has_icon: bool,
    pub size_bytes: i64,
    pub size_computed_at_ms: i64,
}

impl Database {
    pub async fn list_instance_saves_cache(
        &self,
        instance_id: &str,
    ) -> AppResult<Vec<InstanceSaveCacheRow>> {
        let rows = sqlx::query(
            "SELECT instance_id, folder_name, level_dat_mtime_ms, level_dat_size,
                    world_name, game_mode, difficulty, hardcore, mc_version_name,
                    last_played_ms, has_icon, size_bytes, size_computed_at_ms
             FROM instance_saves_cache
             WHERE instance_id = ?",
        )
        .bind(instance_id)
        .fetch_all(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| InstanceSaveCacheRow {
                instance_id: r.get("instance_id"),
                folder_name: r.get("folder_name"),
                level_dat_mtime_ms: r.get("level_dat_mtime_ms"),
                level_dat_size: r.get("level_dat_size"),
                world_name: r.get("world_name"),
                game_mode: r.get("game_mode"),
                difficulty: r.get("difficulty"),
                hardcore: r.get::<i64, _>("hardcore") != 0,
                mc_version_name: r.get("mc_version_name"),
                last_played_ms: r.get("last_played_ms"),
                has_icon: r.get::<i64, _>("has_icon") != 0,
                size_bytes: r.get("size_bytes"),
                size_computed_at_ms: r.get("size_computed_at_ms"),
            })
            .collect())
    }

    /// Atomically upserts modified/new world-save metadata rows and prunes deleted world folders
    /// for `instance_id` inside a single `BEGIN IMMEDIATE` transaction.
    pub async fn sync_instance_saves_cache(
        &self,
        instance_id: &str,
        upserts: &[InstanceSaveCacheRow],
        present_folders: &HashSet<String>,
        prune_missing: bool,
    ) -> AppResult<()> {
        if upserts.is_empty() && !prune_missing {
            return Ok(());
        }
        let mut tx = self.begin_immediate().await?;
        for row in upserts {
            sqlx::query(
                "INSERT INTO instance_saves_cache
                 (instance_id, folder_name, level_dat_mtime_ms, level_dat_size,
                  world_name, game_mode, difficulty, hardcore, mc_version_name,
                  last_played_ms, has_icon, size_bytes, size_computed_at_ms)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(instance_id, folder_name) DO UPDATE SET
                  level_dat_mtime_ms = excluded.level_dat_mtime_ms,
                  level_dat_size = excluded.level_dat_size,
                  world_name = excluded.world_name,
                  game_mode = excluded.game_mode,
                  difficulty = excluded.difficulty,
                  hardcore = excluded.hardcore,
                  mc_version_name = excluded.mc_version_name,
                  last_played_ms = excluded.last_played_ms,
                  has_icon = excluded.has_icon,
                  size_bytes = CASE
                    WHEN excluded.size_computed_at_ms > 0 THEN excluded.size_bytes
                    ELSE instance_saves_cache.size_bytes
                  END,
                  size_computed_at_ms = CASE
                    WHEN excluded.size_computed_at_ms > 0 THEN excluded.size_computed_at_ms
                    ELSE instance_saves_cache.size_computed_at_ms
                  END",
            )
            .bind(instance_id)
            .bind(&row.folder_name)
            .bind(row.level_dat_mtime_ms)
            .bind(row.level_dat_size)
            .bind(&row.world_name)
            .bind(&row.game_mode)
            .bind(&row.difficulty)
            .bind(i64::from(row.hardcore))
            .bind(&row.mc_version_name)
            .bind(row.last_played_ms)
            .bind(i64::from(row.has_icon))
            .bind(row.size_bytes)
            .bind(row.size_computed_at_ms)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }

        if prune_missing {
            let existing: Vec<String> = sqlx::query_scalar(
                "SELECT folder_name FROM instance_saves_cache WHERE instance_id = ?",
            )
            .bind(instance_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
            for folder in existing {
                if !present_folders.contains(&folder) {
                    sqlx::query(
                        "DELETE FROM instance_saves_cache WHERE instance_id = ? AND folder_name = ?",
                    )
                    .bind(instance_id)
                    .bind(&folder)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| AppError::Database(e.to_string()))?;
                }
            }
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn update_instance_save_sizes_batch(
        &self,
        instance_id: &str,
        updates: &[(String, i64)],
        computed_at_ms: i64,
    ) -> AppResult<()> {
        if updates.is_empty() {
            return Ok(());
        }
        let mut tx = self.begin_immediate().await?;
        for (folder, bytes) in updates {
            sqlx::query(
                "UPDATE instance_saves_cache
                 SET size_bytes = ?, size_computed_at_ms = ?
                 WHERE instance_id = ? AND folder_name = ?",
            )
            .bind(*bytes)
            .bind(computed_at_ms)
            .bind(instance_id)
            .bind(folder)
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
