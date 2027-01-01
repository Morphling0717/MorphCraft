use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::Database;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YggdrasilServerRow {
    pub api_root: String,
    pub server_name: String,
    pub raw_metadata_json: String,
    pub non_email_login: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountRow {
    pub id: String,
    pub account_type: String,
    pub username: String,
    pub uuid: String,
    pub login_identifier: Option<String>,
    pub yggdrasil_api_root: Option<String>,
    pub skin_cache_path: Option<String>,
    pub offline_skin_json: Option<String>,
    pub is_default: bool,
    pub created_at: i64,
}

impl Database {
    pub async fn list_yggdrasil_servers(&self) -> AppResult<Vec<YggdrasilServerRow>> {
        let rows = sqlx::query(
            "SELECT api_root, server_name, raw_metadata_json, non_email_login, updated_at
             FROM yggdrasil_servers
             ORDER BY updated_at DESC",
        )
        .fetch_all(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows
            .into_iter()
            .map(|r| YggdrasilServerRow {
                api_root: r.get("api_root"),
                server_name: r.get("server_name"),
                raw_metadata_json: r.get("raw_metadata_json"),
                non_email_login: r.get::<i64, _>("non_email_login") != 0,
                updated_at: r.get("updated_at"),
            })
            .collect())
    }

    pub async fn get_yggdrasil_server(
        &self,
        api_root: &str,
    ) -> AppResult<Option<YggdrasilServerRow>> {
        let row = sqlx::query(
            "SELECT api_root, server_name, raw_metadata_json, non_email_login, updated_at
             FROM yggdrasil_servers WHERE api_root = ?",
        )
        .bind(api_root)
        .fetch_optional(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(row.map(|r| YggdrasilServerRow {
            api_root: r.get("api_root"),
            server_name: r.get("server_name"),
            raw_metadata_json: r.get("raw_metadata_json"),
            non_email_login: r.get::<i64, _>("non_email_login") != 0,
            updated_at: r.get("updated_at"),
        }))
    }

    pub async fn upsert_yggdrasil_server(&self, srv: &YggdrasilServerRow) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query(
            "INSERT INTO yggdrasil_servers (api_root, server_name, raw_metadata_json, non_email_login, updated_at)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(api_root) DO UPDATE SET
               server_name = excluded.server_name,
               raw_metadata_json = excluded.raw_metadata_json,
               non_email_login = excluded.non_email_login,
               updated_at = excluded.updated_at",
        )
        .bind(&srv.api_root)
        .bind(&srv.server_name)
        .bind(&srv.raw_metadata_json)
        .bind(i64::from(srv.non_email_login))
        .bind(srv.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    /// Attempts to delete a Yggdrasil server. Respects `ON DELETE RESTRICT`: fails cleanly with
    /// a user-friendly `Validation` error if accounts still reference it.
    pub async fn delete_yggdrasil_server(&self, api_root: &str) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        let res = sqlx::query("DELETE FROM yggdrasil_servers WHERE api_root = ?")
            .bind(api_root)
            .execute(&mut *tx)
            .await;

        match res {
            Ok(_) => {
                tx.commit()
                    .await
                    .map_err(|e| AppError::Database(e.to_string()))?;
                Ok(())
            }
            Err(e) => {
                let msg = e.to_string();
                let _ = tx.rollback().await;
                if msg.contains("FOREIGN KEY") || msg.contains("CONSTRAINT") {
                    Err(AppError::Validation(
                        "该外置皮肤站仍有已登录的关联账号，请先移除对应账号后再删除皮肤站。"
                            .to_string(),
                    ))
                } else {
                    Err(AppError::Database(msg))
                }
            }
        }
    }

    pub async fn list_accounts(&self) -> AppResult<Vec<AccountRow>> {
        let rows = sqlx::query(
            "SELECT id, account_type, username, uuid, login_identifier, yggdrasil_api_root,
                    skin_cache_path, offline_skin_json, is_default, created_at
             FROM accounts
             ORDER BY is_default DESC, created_at DESC",
        )
        .fetch_all(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(rows.into_iter().map(row_to_account).collect())
    }

    pub async fn get_account(&self, id: &str) -> AppResult<Option<AccountRow>> {
        let row = sqlx::query(
            "SELECT id, account_type, username, uuid, login_identifier, yggdrasil_api_root,
                    skin_cache_path, offline_skin_json, is_default, created_at
             FROM accounts WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(row.map(row_to_account))
    }

    /// Finds an existing account matching `(account_type, uuid, yggdrasil_api_root)` so re-logins
    /// reuse the original `AccountRow.id` and never break `instances.bound_account_id`.
    pub async fn find_account_by_identity(
        &self,
        account_type: &str,
        uuid: &str,
        yggdrasil_api_root: Option<&str>,
    ) -> AppResult<Option<AccountRow>> {
        let row = if let Some(api_root) = yggdrasil_api_root {
            sqlx::query(
                "SELECT id, account_type, username, uuid, login_identifier, yggdrasil_api_root,
                        skin_cache_path, offline_skin_json, is_default, created_at
                 FROM accounts
                 WHERE account_type = ? AND LOWER(uuid) = LOWER(?) AND yggdrasil_api_root = ?
                 ORDER BY is_default DESC, created_at ASC
                 LIMIT 1",
            )
            .bind(account_type)
            .bind(uuid)
            .bind(api_root)
            .fetch_optional(self.read_pool())
            .await
            .map_err(|e| AppError::Database(e.to_string()))?
        } else {
            sqlx::query(
                "SELECT id, account_type, username, uuid, login_identifier, yggdrasil_api_root,
                        skin_cache_path, offline_skin_json, is_default, created_at
                 FROM accounts
                 WHERE account_type = ? AND LOWER(uuid) = LOWER(?) AND yggdrasil_api_root IS NULL
                 ORDER BY is_default DESC, created_at ASC
                 LIMIT 1",
            )
            .bind(account_type)
            .bind(uuid)
            .fetch_optional(self.read_pool())
            .await
            .map_err(|e| AppError::Database(e.to_string()))?
        };
        Ok(row.map(row_to_account))
    }

    pub async fn get_default_account(&self) -> AppResult<Option<AccountRow>> {
        let row = sqlx::query(
            "SELECT id, account_type, username, uuid, login_identifier, yggdrasil_api_root,
                    skin_cache_path, offline_skin_json, is_default, created_at
             FROM accounts
             ORDER BY is_default DESC, created_at DESC
             LIMIT 1",
        )
        .fetch_optional(self.read_pool())
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        Ok(row.map(row_to_account))
    }

    pub async fn upsert_account(&self, acc: &AccountRow) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        let existing_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts")
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        let make_default = acc.is_default || existing_count == 0;
        if make_default {
            sqlx::query("UPDATE accounts SET is_default = 0")
                .execute(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
        }

        sqlx::query(
            "INSERT INTO accounts
             (id, account_type, username, uuid, login_identifier, yggdrasil_api_root,
              skin_cache_path, offline_skin_json, is_default, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
               username = excluded.username,
               uuid = excluded.uuid,
               login_identifier = excluded.login_identifier,
               yggdrasil_api_root = excluded.yggdrasil_api_root,
               skin_cache_path = COALESCE(excluded.skin_cache_path, accounts.skin_cache_path),
               offline_skin_json = COALESCE(excluded.offline_skin_json, accounts.offline_skin_json),
               is_default = MAX(accounts.is_default, excluded.is_default)",
        )
        .bind(&acc.id)
        .bind(&acc.account_type)
        .bind(&acc.username)
        .bind(&acc.uuid)
        .bind(&acc.login_identifier)
        .bind(&acc.yggdrasil_api_root)
        .bind(&acc.skin_cache_path)
        .bind(&acc.offline_skin_json)
        .bind(i64::from(make_default))
        .bind(acc.created_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| AppError::Database(e.to_string()))?;

        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn update_account_username(&self, id: &str, username: &str) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("UPDATE accounts SET username = ? WHERE id = ?")
            .bind(username)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn set_default_account(&self, id: &str) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE id = ?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        if exists == 0 {
            let _ = tx.rollback().await;
            return Err(AppError::Validation(format!("未找到要切换的账号: {id}")));
        }
        sqlx::query("UPDATE accounts SET is_default = 0")
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        sqlx::query("UPDATE accounts SET is_default = 1 WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        tx.commit()
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;
        Ok(())
    }

    pub async fn delete_account(&self, id: &str) -> AppResult<()> {
        let mut tx = self.begin_immediate().await?;
        sqlx::query("DELETE FROM accounts WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(|e| AppError::Database(e.to_string()))?;

        // Ensure another account becomes default if any remain.
        let has_default: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE is_default = 1")
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| AppError::Database(e.to_string()))?;
        if has_default == 0 {
            sqlx::query(
                "UPDATE accounts SET is_default = 1
                 WHERE id = (SELECT id FROM accounts ORDER BY created_at DESC LIMIT 1)",
            )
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

fn row_to_account(r: sqlx::sqlite::SqliteRow) -> AccountRow {
    AccountRow {
        id: r.get("id"),
        account_type: r.get("account_type"),
        username: r.get("username"),
        uuid: r.get("uuid"),
        login_identifier: r.get("login_identifier"),
        yggdrasil_api_root: r.get("yggdrasil_api_root"),
        skin_cache_path: r.get("skin_cache_path"),
        offline_skin_json: r.get("offline_skin_json"),
        is_default: r.get::<i64, _>("is_default") != 0,
        created_at: r.get("created_at"),
    }
}
