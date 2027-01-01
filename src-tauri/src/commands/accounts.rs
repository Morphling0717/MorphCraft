use std::sync::Arc;

use core_auth::{
    MicrosoftDeviceCodeChallenge, YggdrasilLoginResult, authenticate_yggdrasil,
    complete_yggdrasil_profile_selection, create_offline_account,
    discover_and_save_yggdrasil_server, poll_and_complete_microsoft_login,
    start_microsoft_device_code,
};
use core_db::{AccountRow, YggdrasilServerRow};
use core_types::{AppError, CredentialStatusSummary, SafeJsUint, UiErrorPayload};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use crate::state::AppState;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AccountDto {
    pub id: String,
    pub account_type: String,
    pub username: String,
    pub uuid: String,
    pub login_identifier: Option<String>,
    pub yggdrasil_api_root: Option<String>,
    pub is_default: bool,
    pub created_at_ms: SafeJsUint,
}

impl From<AccountRow> for AccountDto {
    fn from(r: AccountRow) -> Self {
        Self {
            id: r.id,
            account_type: r.account_type,
            username: r.username,
            uuid: r.uuid,
            login_identifier: r.login_identifier,
            yggdrasil_api_root: r.yggdrasil_api_root,
            is_default: r.is_default,
            created_at_ms: SafeJsUint::new_saturating(r.created_at.max(0) as u64),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct YggdrasilServerDto {
    pub api_root: String,
    pub server_name: String,
    pub non_email_login: bool,
    pub updated_at_ms: SafeJsUint,
}

impl From<YggdrasilServerRow> for YggdrasilServerDto {
    fn from(r: YggdrasilServerRow) -> Self {
        Self {
            api_root: r.api_root,
            server_name: r.server_name,
            non_email_login: r.non_email_login,
            updated_at_ms: SafeJsUint::new_saturating(r.updated_at.max(0) as u64),
        }
    }
}

#[tauri::command]
pub async fn list_accounts(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<AccountDto>, UiErrorPayload> {
    let rows = state
        .db
        .list_accounts()
        .await
        .map_err(UiErrorPayload::from)?;
    Ok(rows.into_iter().map(AccountDto::from).collect())
}

#[tauri::command]
pub async fn create_offline_account_cmd(
    state: State<'_, Arc<AppState>>,
    username: String,
    custom_uuid: Option<String>,
) -> Result<AccountDto, UiErrorPayload> {
    let row = create_offline_account(&state.db, &username, custom_uuid.as_deref())
        .await
        .map_err(UiErrorPayload::from)?;
    Ok(AccountDto::from(row))
}

#[tauri::command]
pub async fn set_default_account(
    state: State<'_, Arc<AppState>>,
    account_id: String,
) -> Result<(), UiErrorPayload> {
    state
        .db
        .set_default_account(&account_id)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn delete_account(
    state: State<'_, Arc<AppState>>,
    account_id: String,
) -> Result<(), UiErrorPayload> {
    if state.claims.is_in_use(&account_id) {
        return Err(UiErrorPayload::from(AppError::InstanceBusy {
            instance_id: account_id,
            reason: "该账号正用于运行中的游戏实例，请先停止游戏后再删除账号".to_string(),
        }));
    }
    state
        .db
        .delete_account(&account_id)
        .await
        .map_err(UiErrorPayload::from)?;
    state.visuals.skin_avatars.invalidate(&account_id);
    let aid_purge = account_id.clone();
    let paths_purge = state.paths.clone();
    let _ = tokio::task::spawn_blocking(move || {
        crate::visual_assets::skin_avatar::purge_all_account_skin_files(&aid_purge, &paths_purge);
    })
    .await;
    for key in [
        format!("ms_tokens:{account_id}"),
        format!("ygg_tokens:{account_id}"),
        format!("ygg_access:{account_id}"),
        format!("ygg_client:{account_id}"),
    ] {
        let _ = state.vault.delete_secret_async(&key).await;
    }
    state.claims.remove_account(&account_id);
    Ok(())
}

#[tauri::command]
pub async fn list_yggdrasil_servers(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<YggdrasilServerDto>, UiErrorPayload> {
    let rows = state
        .db
        .list_yggdrasil_servers()
        .await
        .map_err(UiErrorPayload::from)?;
    Ok(rows.into_iter().map(YggdrasilServerDto::from).collect())
}

#[tauri::command]
pub async fn discover_yggdrasil_server(
    state: State<'_, Arc<AppState>>,
    input_url_or_dnd: String,
) -> Result<YggdrasilServerDto, UiErrorPayload> {
    let row = discover_and_save_yggdrasil_server(&state.net, &state.db, &input_url_or_dnd)
        .await
        .map_err(UiErrorPayload::from)?;
    Ok(YggdrasilServerDto::from(row))
}

#[tauri::command]
pub async fn delete_yggdrasil_server(
    state: State<'_, Arc<AppState>>,
    api_root: String,
) -> Result<(), UiErrorPayload> {
    state
        .db
        .delete_yggdrasil_server(&api_root)
        .await
        .map_err(UiErrorPayload::from)
}

async fn invalidate_relogged_account_skin(state: &AppState, account_id: &str) {
    state.visuals.skin_avatars.invalidate(account_id);
    if let Ok(Some(acc)) = state.db.get_account(account_id).await {
        let paths = state.paths.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _ =
                crate::visual_assets::skin_avatar::clear_account_remote_skin_cache(&acc, &paths);
        })
        .await;
    }
}

#[tauri::command]
pub async fn login_yggdrasil(
    state: State<'_, Arc<AppState>>,
    api_root: String,
    identifier: String,
    password: String,
) -> Result<YggdrasilLoginResult, UiErrorPayload> {
    let res = authenticate_yggdrasil(
        &state.net,
        &state.db,
        &state.vault,
        &api_root,
        &identifier,
        &password,
    )
    .await
    .map_err(UiErrorPayload::from)?;
    if let YggdrasilLoginResult::Authenticated { ref account_id, .. } = res {
        invalidate_relogged_account_skin(&state, account_id).await;
    }
    Ok(res)
}

#[tauri::command]
pub async fn select_yggdrasil_profile(
    state: State<'_, Arc<AppState>>,
    pending_session_key: String,
    profile_id: String,
    profile_name: String,
) -> Result<YggdrasilLoginResult, UiErrorPayload> {
    let res = complete_yggdrasil_profile_selection(
        &state.net,
        &state.db,
        &state.vault,
        &pending_session_key,
        &profile_id,
        &profile_name,
    )
    .await
    .map_err(UiErrorPayload::from)?;
    if let YggdrasilLoginResult::Authenticated { ref account_id, .. } = res {
        invalidate_relogged_account_skin(&state, account_id).await;
    }
    Ok(res)
}

#[tauri::command]
pub async fn set_runtime_ms_client_id(
    state: State<'_, Arc<AppState>>,
    client_id: Option<String>,
) -> Result<CredentialStatusSummary, UiErrorPayload> {
    let cleaned = client_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    match cleaned.as_deref() {
        Some(v) => state
            .vault
            .set_secret_async("secret_override:ms_client_id", v)
            .await
            .map_err(UiErrorPayload::from)?,
        None => state
            .vault
            .delete_secret_async("secret_override:ms_client_id")
            .await
            .map_err(UiErrorPayload::from)?,
    }
    let mut sec = state.secrets.write();
    sec.set_runtime_ms_client_id(cleaned);
    Ok(sec.status_summary())
}

#[tauri::command]
pub async fn start_microsoft_login(
    state: State<'_, Arc<AppState>>,
    override_client_id: Option<String>,
) -> Result<MicrosoftDeviceCodeChallenge, UiErrorPayload> {
    if let Some(cid) = override_client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let _ = state
            .vault
            .set_secret_async("secret_override:ms_client_id", cid)
            .await;
        state
            .secrets
            .write()
            .set_runtime_ms_client_id(Some(cid.to_string()));
    }

    let resolved_cid = state
        .secrets
        .read()
        .ms_client_id()
        .map(ToString::to_string)
        .unwrap_or_default();

    start_microsoft_device_code(&state.net, &resolved_cid)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn complete_microsoft_login(
    state: State<'_, Arc<AppState>>,
    device_code: String,
    interval_sec: u32,
    expires_in_sec: u32,
) -> Result<AccountDto, UiErrorPayload> {
    let resolved_cid = state
        .secrets
        .read()
        .ms_client_id()
        .map(ToString::to_string)
        .unwrap_or_default();

    let (attempt_seq, token) = state.begin_ms_login_attempt();

    let result = poll_and_complete_microsoft_login(
        &state.net,
        &state.db,
        &state.vault,
        &resolved_cid,
        &device_code,
        interval_sec,
        expires_in_sec,
        token,
    )
    .await;

    state.finish_ms_login_attempt(attempt_seq);
    let row = result.map_err(UiErrorPayload::from)?;
    invalidate_relogged_account_skin(&state, &row.id).await;

    Ok(AccountDto::from(row))
}

#[tauri::command]
pub async fn cancel_microsoft_login(
    state: State<'_, Arc<AppState>>,
) -> Result<bool, UiErrorPayload> {
    Ok(state.cancel_active_ms_login())
}
