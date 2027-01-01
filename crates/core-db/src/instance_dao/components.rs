use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Database;
use crate::storage_dao::instance_file_dao::clear_peer_sync_fingerprint_tx;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceComponentRow {
    pub instance_id: String,
    pub component_uid: String,
    pub component_name: String,
    pub version: String,
    pub priority_order: i64,
    pub important: bool,
    pub dependency_only: bool,
    pub enabled: bool,
    pub custom_patch_json: Option<String>,
}

impl Database {
    pub async fn list_instance_components(
        &self,
        instance_id: &str,
    ) -> AppResult<Vec<InstanceComponentRow>> {
        let rows = sqlx::query(
            "SELECT instance_id, component_uid, component_name, version, priority_order,
                    important, dependency_only, enabled, custom_patch_json
             FROM instance_components
             WHERE instance_id = ?
             ORDER BY priority_order ASC, component_uid ASC",
        )
        .bind(instance_id)
        .fetch_all(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows.into_iter().map(row_to_component).collect())
    }

    pub async fn replace_instance_components(
        &self,
        instance_id: &str,
        components: &[InstanceComponentRow],
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("DELETE FROM instance_components WHERE instance_id = ?")
            .bind(instance_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        for comp in components {
            insert_component_row(&mut tx, instance_id, comp).await?;
        }

        let (primary_loader, primary_ver) = derive_primary_loader_from_components(components);
        sqlx::query(
            "UPDATE instances
             SET primary_loader = ?, primary_loader_version = ?, peer_sync_fingerprint = NULL
             WHERE id = ?",
        )
        .bind(&primary_loader)
        .bind(&primary_ver)
        .bind(instance_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    /// Atomically updates `instances.mc_version` together with `instance_components` and
    /// `primary_loader` summary inside a single `BEGIN IMMEDIATE` transaction (used when
    /// syncing or evolving an existing instance across MC versions).
    pub async fn update_instance_mc_version_and_components(
        &self,
        instance_id: &str,
        mc_version: &str,
        components: &[InstanceComponentRow],
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("DELETE FROM instance_components WHERE instance_id = ?")
            .bind(instance_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        for comp in components {
            insert_component_row(&mut tx, instance_id, comp).await?;
        }

        let (primary_loader, primary_ver) = derive_primary_loader_from_components(components);
        sqlx::query(
            "UPDATE instances
             SET mc_version = ?, primary_loader = ?, primary_loader_version = ?,
                 peer_sync_fingerprint = NULL
             WHERE id = ?",
        )
        .bind(mc_version)
        .bind(&primary_loader)
        .bind(&primary_ver)
        .bind(instance_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn upsert_instance_component(&self, comp: &InstanceComponentRow) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        insert_component_row(&mut tx, &comp.instance_id, comp).await?;
        sync_primary_loader_summary(&mut tx, &comp.instance_id).await?;
        clear_peer_sync_fingerprint_tx(&mut tx, &comp.instance_id).await?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn remove_instance_component(
        &self,
        instance_id: &str,
        component_uid: &str,
    ) -> AppResult<()> {
        if component_uid == "net.minecraft" {
            return Err(AppError::Internal(
                "禁止卸载核心主组件 net.minecraft".to_string(),
            ));
        }

        let mut tx = self.begin_immediate().await?;
        let important_flag: Option<i64> = sqlx::query_scalar(
            "SELECT important FROM instance_components WHERE instance_id = ? AND component_uid = ?",
        )
        .bind(instance_id)
        .bind(component_uid)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        if important_flag == Some(1) {
            return Err(AppError::Internal(format!(
                "核心锚点组件 {component_uid} 不可卸载"
            )));
        }

        sqlx::query("DELETE FROM instance_components WHERE instance_id = ? AND component_uid = ?")
            .bind(instance_id)
            .bind(component_uid)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        sync_primary_loader_summary(&mut tx, instance_id).await?;
        clear_peer_sync_fingerprint_tx(&mut tx, instance_id).await?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn update_instance_component_custom_patch(
        &self,
        instance_id: &str,
        component_uid: &str,
        custom_patch_json: Option<&str>,
    ) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "UPDATE instance_components
             SET custom_patch_json = ?
             WHERE instance_id = ? AND component_uid = ?",
        )
        .bind(custom_patch_json)
        .bind(instance_id)
        .bind(component_uid)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        clear_peer_sync_fingerprint_tx(&mut tx, instance_id).await?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }
}

fn row_to_component(r: sqlx::sqlite::SqliteRow) -> InstanceComponentRow {
    InstanceComponentRow {
        instance_id: r.get("instance_id"),
        component_uid: r.get("component_uid"),
        component_name: r.get("component_name"),
        version: r.get("version"),
        priority_order: r.get("priority_order"),
        important: r.get::<i64, _>("important") != 0,
        dependency_only: r.get::<i64, _>("dependency_only") != 0,
        enabled: r.get::<i64, _>("enabled") != 0,
        custom_patch_json: r.get("custom_patch_json"),
    }
}

pub(super) async fn insert_component_row(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    instance_id: &str,
    comp: &InstanceComponentRow,
) -> AppResult<()> {
    sqlx::query(
        "INSERT OR REPLACE INTO instance_components
         (instance_id, component_uid, component_name, version, priority_order,
          important, dependency_only, enabled, custom_patch_json)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(instance_id)
    .bind(&comp.component_uid)
    .bind(&comp.component_name)
    .bind(&comp.version)
    .bind(comp.priority_order)
    .bind(i64::from(comp.important))
    .bind(i64::from(comp.dependency_only))
    .bind(i64::from(comp.enabled))
    .bind(&comp.custom_patch_json)
    .execute(&mut **tx)
    .await
    .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

async fn sync_primary_loader_summary(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    instance_id: &str,
) -> AppResult<()> {
    let rows = sqlx::query(
        "SELECT instance_id, component_uid, component_name, version, priority_order,
                important, dependency_only, enabled, custom_patch_json
         FROM instance_components
         WHERE instance_id = ?
         ORDER BY priority_order ASC",
    )
    .bind(instance_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(|e| AppError::Database(e.to_string()))?;

    let comps: Vec<InstanceComponentRow> = rows.into_iter().map(row_to_component).collect();
    let (primary_loader, primary_ver) = derive_primary_loader_from_components(&comps);

    sqlx::query("UPDATE instances SET primary_loader = ?, primary_loader_version = ? WHERE id = ?")
        .bind(&primary_loader)
        .bind(&primary_ver)
        .bind(instance_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

pub fn derive_primary_loader_from_components(
    components: &[InstanceComponentRow],
) -> (String, Option<String>) {
    let mut enabled: Vec<&InstanceComponentRow> = components.iter().filter(|c| c.enabled).collect();
    enabled.sort_by(|a, b| {
        a.priority_order
            .cmp(&b.priority_order)
            .then_with(|| a.component_uid.cmp(&b.component_uid))
    });
    for c in &enabled {
        match c.component_uid.as_str() {
            "net.minecraftforge" => return ("forge".to_string(), Some(c.version.clone())),
            "net.neoforged" => return ("neoforge".to_string(), Some(c.version.clone())),
            "net.fabricmc.fabric-loader" => return ("fabric".to_string(), Some(c.version.clone())),
            "org.quiltmc.quilt-loader" => return ("quilt".to_string(), Some(c.version.clone())),
            "com.cleanroommc" => return ("cleanroom".to_string(), Some(c.version.clone())),
            "net.legacyfabric.fabric-loader" => {
                return ("legacyfabric".to_string(), Some(c.version.clone()));
            }
            _ => {}
        }
    }
    for c in &enabled {
        if c.component_uid == "optifine.OptiFine" {
            return ("optifine".to_string(), Some(c.version.clone()));
        }
        if c.component_uid == "com.mumfrey.liteloader" {
            return ("liteloader".to_string(), Some(c.version.clone()));
        }
    }
    ("vanilla".to_string(), None)
}
