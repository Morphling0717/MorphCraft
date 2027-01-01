pub mod components;
pub mod process_dao;

pub use components::{InstanceComponentRow, derive_primary_loader_from_components};
pub use process_dao::RunningProcessRow;

use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Database;
use crate::instance_dao::components::insert_component_row;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceRow {
    pub id: String,
    pub name: String,
    pub mc_version: String,
    pub primary_loader: String,
    pub primary_loader_version: Option<String>,
    pub install_stage: String,
    pub custom_game_dir: Option<String>,
    pub icon_path: Option<String>,
    pub bound_account_id: Option<String>,
    pub java_override_path: Option<String>,
    pub jvm_memory_mode: String,
    pub jvm_max_mb: Option<i64>,
    pub jvm_gc_preset: String,
    pub extra_jvm_args: Option<String>,
    pub gpu_preference: String,
    pub ime_guard_policy: String,
    pub pre_load_hook: Option<String>,
    pub pre_launch_hook: Option<String>,
    pub wrapper_command: Option<String>,
    pub post_exit_hook: Option<String>,
    pub post_exit_policy: String,
    pub modpack_meta_json: Option<String>,
    pub peer_sync_fingerprint: Option<String>,
    pub registered_shortcuts_json: Option<String>,
    pub last_exit_abnormal: bool,
    pub last_played_at: Option<i64>,
    pub total_playtime_sec: i64,
    pub created_at: i64,
}

impl Database {
    pub async fn list_instances(&self) -> AppResult<Vec<InstanceRow>> {
        let rows = sqlx::query(
            "SELECT id, name, mc_version, primary_loader, primary_loader_version, install_stage,
                    custom_game_dir, icon_path, bound_account_id, java_override_path,
                    jvm_memory_mode, jvm_max_mb, jvm_gc_preset, extra_jvm_args,
                    gpu_preference, ime_guard_policy, pre_load_hook, pre_launch_hook,
                    wrapper_command, post_exit_hook, post_exit_policy, modpack_meta_json,
                    peer_sync_fingerprint, registered_shortcuts_json, last_exit_abnormal,
                    last_played_at, total_playtime_sec, created_at
             FROM instances
             ORDER BY COALESCE(last_played_at, created_at) DESC",
        )
        .fetch_all(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows.into_iter().map(row_to_instance).collect())
    }

    pub async fn get_instance(&self, id: &str) -> AppResult<Option<InstanceRow>> {
        let row = sqlx::query(
            "SELECT id, name, mc_version, primary_loader, primary_loader_version, install_stage,
                    custom_game_dir, icon_path, bound_account_id, java_override_path,
                    jvm_memory_mode, jvm_max_mb, jvm_gc_preset, extra_jvm_args,
                    gpu_preference, ime_guard_policy, pre_load_hook, pre_launch_hook,
                    wrapper_command, post_exit_hook, post_exit_policy, modpack_meta_json,
                    peer_sync_fingerprint, registered_shortcuts_json, last_exit_abnormal,
                    last_played_at, total_playtime_sec, created_at
             FROM instances WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(row.map(row_to_instance))
    }

    pub async fn get_instance_by_id_or_name(
        &self,
        id_or_name: &str,
    ) -> AppResult<Option<InstanceRow>> {
        if let Some(exact) = self.get_instance(id_or_name).await? {
            return Ok(Some(exact));
        }
        let row = sqlx::query(
            "SELECT id, name, mc_version, primary_loader, primary_loader_version, install_stage,
                    custom_game_dir, icon_path, bound_account_id, java_override_path,
                    jvm_memory_mode, jvm_max_mb, jvm_gc_preset, extra_jvm_args,
                    gpu_preference, ime_guard_policy, pre_load_hook, pre_launch_hook,
                    wrapper_command, post_exit_hook, post_exit_policy, modpack_meta_json,
                    peer_sync_fingerprint, registered_shortcuts_json, last_exit_abnormal,
                    last_played_at, total_playtime_sec, created_at
             FROM instances WHERE LOWER(name) = LOWER(?) LIMIT 1",
        )
        .bind(id_or_name)
        .fetch_optional(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(row.map(row_to_instance))
    }

    pub async fn create_instance_with_components(
        &self,
        inst: &InstanceRow,
        components: &[InstanceComponentRow],
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "INSERT INTO instances
             (id, name, mc_version, primary_loader, primary_loader_version, install_stage,
              custom_game_dir, icon_path, bound_account_id, java_override_path,
              jvm_memory_mode, jvm_max_mb, jvm_gc_preset, extra_jvm_args,
              gpu_preference, ime_guard_policy, pre_load_hook, pre_launch_hook,
              wrapper_command, post_exit_hook, post_exit_policy, modpack_meta_json,
              peer_sync_fingerprint, registered_shortcuts_json, last_exit_abnormal,
              last_played_at, total_playtime_sec, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&inst.id)
        .bind(&inst.name)
        .bind(&inst.mc_version)
        .bind(&inst.primary_loader)
        .bind(&inst.primary_loader_version)
        .bind(&inst.install_stage)
        .bind(&inst.custom_game_dir)
        .bind(&inst.icon_path)
        .bind(&inst.bound_account_id)
        .bind(&inst.java_override_path)
        .bind(&inst.jvm_memory_mode)
        .bind(inst.jvm_max_mb)
        .bind(&inst.jvm_gc_preset)
        .bind(&inst.extra_jvm_args)
        .bind(&inst.gpu_preference)
        .bind(&inst.ime_guard_policy)
        .bind(&inst.pre_load_hook)
        .bind(&inst.pre_launch_hook)
        .bind(&inst.wrapper_command)
        .bind(&inst.post_exit_hook)
        .bind(&inst.post_exit_policy)
        .bind(&inst.modpack_meta_json)
        .bind(&inst.peer_sync_fingerprint)
        .bind(&inst.registered_shortcuts_json)
        .bind(i64::from(inst.last_exit_abnormal))
        .bind(inst.last_played_at)
        .bind(inst.total_playtime_sec)
        .bind(inst.created_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        for comp in components {
            insert_component_row(&mut tx, &inst.id, comp).await?;
        }

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn update_instance_install_stage(&self, id: &str, stage: &str) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("UPDATE instances SET install_stage = ? WHERE id = ?")
            .bind(stage)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn update_instance_modpack_meta(
        &self,
        id: &str,
        modpack_meta_json: Option<&str>,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("UPDATE instances SET modpack_meta_json = ? WHERE id = ?")
            .bind(modpack_meta_json)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn set_instance_peer_sync_fingerprint(
        &self,
        id: &str,
        fingerprint: Option<&str>,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("UPDATE instances SET peer_sync_fingerprint = ? WHERE id = ?")
            .bind(fingerprint)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn find_instances_by_peer_sync_fingerprint(
        &self,
        fingerprint: &str,
    ) -> AppResult<Vec<InstanceRow>> {
        let rows = sqlx::query(
            "SELECT id, name, mc_version, primary_loader, primary_loader_version, install_stage,
                    custom_game_dir, icon_path, bound_account_id, java_override_path,
                    jvm_memory_mode, jvm_max_mb, jvm_gc_preset, extra_jvm_args,
                    gpu_preference, ime_guard_policy, pre_load_hook, pre_launch_hook,
                    wrapper_command, post_exit_hook, post_exit_policy, modpack_meta_json,
                    peer_sync_fingerprint, registered_shortcuts_json, last_exit_abnormal,
                    last_played_at, total_playtime_sec, created_at
             FROM instances
             WHERE peer_sync_fingerprint = ?
             ORDER BY COALESCE(last_played_at, created_at) DESC",
        )
        .bind(fingerprint)
        .fetch_all(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows.into_iter().map(row_to_instance).collect())
    }

    pub async fn update_instance_modpack_and_version(
        &self,
        id: &str,
        mc_version: &str,
        modpack_meta_json: Option<&str>,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "UPDATE instances
             SET mc_version = ?, modpack_meta_json = ?, peer_sync_fingerprint = NULL
             WHERE id = ?",
        )
        .bind(mc_version)
        .bind(modpack_meta_json)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn update_instance_runtime_settings(
        &self,
        id: &str,
        java_override_path: Option<&str>,
        jvm_memory_mode: &str,
        jvm_max_mb: Option<i64>,
        extra_jvm_args: Option<&str>,
        gpu_preference: &str,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "UPDATE instances
             SET java_override_path = ?, jvm_memory_mode = ?, jvm_max_mb = ?,
                 extra_jvm_args = ?, gpu_preference = ?
             WHERE id = ?",
        )
        .bind(java_override_path)
        .bind(jvm_memory_mode)
        .bind(jvm_max_mb)
        .bind(extra_jvm_args)
        .bind(gpu_preference)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_instance_geek_settings(
        &self,
        id: &str,
        bound_account_id: Option<&str>,
        ime_guard_policy: &str,
        jvm_gc_preset: &str,
        pre_load_hook: Option<&str>,
        pre_launch_hook: Option<&str>,
        wrapper_command: Option<&str>,
        post_exit_hook: Option<&str>,
        post_exit_policy: &str,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "UPDATE instances
             SET bound_account_id = ?, ime_guard_policy = ?, jvm_gc_preset = ?,
                 pre_load_hook = ?, pre_launch_hook = ?, wrapper_command = ?,
                 post_exit_hook = ?, post_exit_policy = ?
             WHERE id = ?",
        )
        .bind(bound_account_id)
        .bind(ime_guard_policy)
        .bind(jvm_gc_preset)
        .bind(pre_load_hook)
        .bind(pre_launch_hook)
        .bind(wrapper_command)
        .bind(post_exit_hook)
        .bind(post_exit_policy)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    /// Atomically persists both standard runtime settings and geek/hook settings inside ONE
    /// `BEGIN IMMEDIATE` transaction so saving Instance Options can never partially commit.
    #[allow(clippy::too_many_arguments)]
    pub async fn update_instance_all_settings(
        &self,
        id: &str,
        java_override_path: Option<&str>,
        jvm_memory_mode: &str,
        jvm_max_mb: Option<i64>,
        extra_jvm_args: Option<&str>,
        gpu_preference: &str,
        bound_account_id: Option<&str>,
        ime_guard_policy: &str,
        jvm_gc_preset: &str,
        pre_load_hook: Option<&str>,
        pre_launch_hook: Option<&str>,
        wrapper_command: Option<&str>,
        post_exit_hook: Option<&str>,
        post_exit_policy: &str,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "UPDATE instances
             SET java_override_path = ?, jvm_memory_mode = ?, jvm_max_mb = ?,
                 extra_jvm_args = ?, gpu_preference = ?,
                 bound_account_id = ?, ime_guard_policy = ?, jvm_gc_preset = ?,
                 pre_load_hook = ?, pre_launch_hook = ?, wrapper_command = ?,
                 post_exit_hook = ?, post_exit_policy = ?
             WHERE id = ?",
        )
        .bind(java_override_path)
        .bind(jvm_memory_mode)
        .bind(jvm_max_mb)
        .bind(extra_jvm_args)
        .bind(gpu_preference)
        .bind(bound_account_id)
        .bind(ime_guard_policy)
        .bind(jvm_gc_preset)
        .bind(pre_load_hook)
        .bind(pre_launch_hook)
        .bind(wrapper_command)
        .bind(post_exit_hook)
        .bind(post_exit_policy)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn append_instance_registered_shortcut(
        &self,
        id: &str,
        shortcut_path: &str,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        let existing: Option<String> =
            sqlx::query_scalar("SELECT registered_shortcuts_json FROM instances WHERE id = ?")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?
                .flatten();

        let mut list: Vec<String> = existing
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
            .unwrap_or_default();
        if !list.iter().any(|p| p == shortcut_path) {
            list.push(shortcut_path.to_string());
        }
        let encoded = serde_json::to_string(&list)?;
        sqlx::query("UPDATE instances SET registered_shortcuts_json = ? WHERE id = ?")
            .bind(encoded)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn clear_instance_abnormal_flag(&self, id: &str) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("UPDATE instances SET last_exit_abnormal = 0 WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn add_instance_playtime(
        &self,
        id: &str,
        added_sec: i64,
        last_played_at_ms: i64,
        abnormal_exit: Option<bool>,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        if let Some(abn) = abnormal_exit {
            sqlx::query(
                "UPDATE instances
                 SET total_playtime_sec = total_playtime_sec + ?,
                     last_played_at = ?,
                     last_exit_abnormal = ?
                 WHERE id = ?",
            )
            .bind(added_sec.max(0))
            .bind(last_played_at_ms)
            .bind(i64::from(abn))
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        } else {
            sqlx::query(
                "UPDATE instances
                 SET total_playtime_sec = total_playtime_sec + ?,
                     last_played_at = ?
                 WHERE id = ?",
            )
            .bind(added_sec.max(0))
            .bind(last_played_at_ms)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        }
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn delete_instance(&self, id: &str) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("DELETE FROM instances WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }
}

fn row_to_instance(r: sqlx::sqlite::SqliteRow) -> InstanceRow {
    InstanceRow {
        id: r.get("id"),
        name: r.get("name"),
        mc_version: r.get("mc_version"),
        primary_loader: r.get("primary_loader"),
        primary_loader_version: r.get("primary_loader_version"),
        install_stage: r.get("install_stage"),
        custom_game_dir: r.get("custom_game_dir"),
        icon_path: r.get("icon_path"),
        bound_account_id: r.get("bound_account_id"),
        java_override_path: r.get("java_override_path"),
        jvm_memory_mode: r.get("jvm_memory_mode"),
        jvm_max_mb: r.get("jvm_max_mb"),
        jvm_gc_preset: r.get("jvm_gc_preset"),
        extra_jvm_args: r.get("extra_jvm_args"),
        gpu_preference: r.get("gpu_preference"),
        ime_guard_policy: r.get("ime_guard_policy"),
        pre_load_hook: r.get("pre_load_hook"),
        pre_launch_hook: r.get("pre_launch_hook"),
        wrapper_command: r.get("wrapper_command"),
        post_exit_hook: r.get("post_exit_hook"),
        post_exit_policy: r.get("post_exit_policy"),
        modpack_meta_json: r.get("modpack_meta_json"),
        peer_sync_fingerprint: r.get("peer_sync_fingerprint"),
        registered_shortcuts_json: r.get("registered_shortcuts_json"),
        last_exit_abnormal: r.get::<i64, _>("last_exit_abnormal") != 0,
        last_played_at: r.get("last_played_at"),
        total_playtime_sec: r.get("total_playtime_sec"),
        created_at: r.get("created_at"),
    }
}
