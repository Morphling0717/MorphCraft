use std::sync::OnceLock;
use std::time::{Duration, Instant};

use core_db::{AccountRow, Database};
use core_net::NetClient;
use core_types::{AppError, AppResult, unix_timestamp_ms};
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use tracing::warn;
use uuid::Uuid;

use crate::claim_lock::{AccountClaimGuard, AccountClaimRegistry};
use crate::vault::CredentialVault;

use super::discovery::discover_and_save_yggdrasil_server;
use super::ssrf::{normalize_api_root, read_bounded_utf8, read_ygg_json};
use super::{YGG_HTTP_TIMEOUT, YggdrasilLoginResult, YggdrasilProfileOption};

const PENDING_SESSION_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_PENDING_SESSIONS: usize = 64;
const YGG_VALIDATE_WARM_TTL: Duration = Duration::from_secs(15 * 60);
const YGG_METADATA_FRESH_MS: i64 = 6 * 3600 * 1000;
const YGG_METADATA_BG_REFRESH_MS: i64 = 30 * 60 * 1000;

static RECENT_YGG_VALIDATIONS: OnceLock<DashMap<String, ([u8; 32], Instant)>> = OnceLock::new();

fn recent_ygg_validations() -> &'static DashMap<String, ([u8; 32], Instant)> {
    RECENT_YGG_VALIDATIONS.get_or_init(DashMap::new)
}

fn token_digest(token: &str) -> [u8; 32] {
    *blake3::hash(token.as_bytes()).as_bytes()
}

fn mark_ygg_token_validated(account_id: &str, access_token: &str) {
    let map = recent_ygg_validations();
    if map.len() >= 64 {
        map.retain(|_, (_, ts)| ts.elapsed() < YGG_VALIDATE_WARM_TTL);
    }
    if map.len() < 64 {
        map.insert(
            account_id.to_string(),
            (token_digest(access_token), Instant::now()),
        );
    }
}

fn is_ygg_token_warm_validated(account_id: &str, access_token: &str) -> bool {
    let Some(entry) = recent_ygg_validations().get(account_id) else {
        return false;
    };
    let (digest, ts) = *entry.value();
    digest == token_digest(access_token) && ts.elapsed() < YGG_VALIDATE_WARM_TTL
}

#[derive(Serialize, Deserialize)]
struct StoredYggTokens {
    access_token: String,
    client_token: String,
}

impl std::fmt::Debug for StoredYggTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredYggTokens")
            .field("access_token", &"[REDACTED]")
            .field("client_token", &"[REDACTED]")
            .finish()
    }
}

async fn save_ygg_tokens_atomic(
    vault: &CredentialVault,
    account_id: &str,
    access_token: &str,
    client_token: &str,
) -> AppResult<()> {
    let payload = serde_json::to_string(&StoredYggTokens {
        access_token: access_token.to_string(),
        client_token: client_token.to_string(),
    })?;
    vault
        .set_secret_async(&format!("ygg_tokens:{account_id}"), &payload)
        .await?;
    // Clean up legacy split keys if present so stale values never linger
    let _ = vault
        .delete_secret_async(&format!("ygg_access:{account_id}"))
        .await;
    let _ = vault
        .delete_secret_async(&format!("ygg_client:{account_id}"))
        .await;
    Ok(())
}

async fn load_ygg_tokens(vault: &CredentialVault, account_id: &str) -> AppResult<(String, String)> {
    if let Some(raw) = vault
        .get_secret_async(&format!("ygg_tokens:{account_id}"))
        .await?
        && let Ok(parsed) = serde_json::from_str::<StoredYggTokens>(raw.as_str())
    {
        return Ok((parsed.access_token, parsed.client_token));
    }
    // Backward-compatible read of legacy split keys (`ygg_access:` + `ygg_client:`)
    let access = vault
        .get_secret_async(&format!("ygg_access:{account_id}"))
        .await?
        .ok_or_else(|| AppError::Auth("外置登录凭证缺失，请重新登录该账号。".to_string()))?;
    let client = vault
        .get_secret_async(&format!("ygg_client:{account_id}"))
        .await?
        .map(|z| z.to_string())
        .unwrap_or_default();
    Ok((access.to_string(), client))
}

#[derive(Clone)]
struct PendingYggdrasilSession {
    access_token: String,
    client_token: String,
    api_root: String,
    login_identifier: String,
    expires_at: Instant,
}

impl std::fmt::Debug for PendingYggdrasilSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingYggdrasilSession")
            .field("access_token", &"[REDACTED]")
            .field("client_token", &"[REDACTED]")
            .field("api_root", &self.api_root)
            .field("login_identifier", &self.login_identifier)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

static PENDING_YGG_SESSIONS: OnceLock<DashMap<String, PendingYggdrasilSession>> = OnceLock::new();

fn pending_sessions() -> &'static DashMap<String, PendingYggdrasilSession> {
    PENDING_YGG_SESSIONS.get_or_init(DashMap::new)
}

fn store_pending_session(key: String, session: PendingYggdrasilSession) {
    let map = pending_sessions();
    let now = Instant::now();
    map.retain(|_, v| v.expires_at > now);
    if map.len() >= MAX_PENDING_SESSIONS {
        // Evict the soonest-to-expire entry
        if let Some(oldest_key) = map
            .iter()
            .min_by_key(|e| e.value().expires_at)
            .map(|e| e.key().clone())
        {
            map.remove(&oldest_key);
        }
    }
    map.insert(key, session);
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct YggAuthResponse {
    access_token: String,
    client_token: String,
    #[serde(default)]
    available_profiles: Vec<YggdrasilProfileOption>,
    selected_profile: Option<YggdrasilProfileOption>,
}

impl std::fmt::Debug for YggAuthResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YggAuthResponse")
            .field("access_token", &"[REDACTED]")
            .field("client_token", &"[REDACTED]")
            .field("available_profiles", &self.available_profiles)
            .field("selected_profile", &self.selected_profile)
            .finish()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct YggErrorResponse {
    error_message: Option<String>,
    error: Option<String>,
}

pub async fn authenticate_yggdrasil(
    net: &NetClient,
    db: &Database,
    vault: &CredentialVault,
    api_root: &str,
    identifier: &str,
    password: &str,
) -> AppResult<YggdrasilLoginResult> {
    let root = normalize_api_root(api_root)?;
    if db.get_yggdrasil_server(&root).await?.is_none() {
        discover_and_save_yggdrasil_server(net, db, &root).await?;
    }

    let client_token = Uuid::now_v7().simple().to_string();
    let payload = serde_json::json!({
        "agent": { "name": "Minecraft", "version": 1 },
        "username": identifier.trim(),
        "password": password,
        "clientToken": client_token,
        "requestUser": true
    });

    let url = format!("{root}authserver/authenticate");
    // `lan_no_redirect` permits self-hosted campus/NAS servers while preventing HTTP 307/308
    // from forwarding plaintext credentials cross-origin!
    let resp = net
        .send_lan_permitted_request_with_proxy_bypass(
            YGG_HTTP_TIMEOUT,
            "连接外置登录认证接口",
            |client| client.post(&url).json(&payload),
        )
        .await?;

    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let body = read_bounded_utf8(resp, &url).await.unwrap_or_default();
        let msg = serde_json::from_str::<YggErrorResponse>(&body)
            .ok()
            .and_then(|e| e.error_message.or(e.error))
            .unwrap_or_else(|| format!("HTTP {status}"));
        return Err(AppError::Auth(format!("外置登录失败：{msg}")));
    }

    let parsed: YggAuthResponse = read_ygg_json(resp, &url, "解析外置登录响应失败").await?;

    if let Some(profile) = parsed.selected_profile {
        let acc = persist_yggdrasil_account(
            db,
            vault,
            &root,
            identifier.trim(),
            &profile,
            &parsed.access_token,
            &parsed.client_token,
        )
        .await?;
        return Ok(YggdrasilLoginResult::Authenticated {
            account_id: acc.id,
            username: acc.username,
            uuid: acc.uuid,
        });
    }

    if parsed.available_profiles.is_empty() {
        return Err(AppError::Auth(
            "该皮肤站账号下尚未创建任何游戏角色，请先前往皮肤站网页创建角色。".to_string(),
        ));
    }

    if parsed.available_profiles.len() == 1 {
        let only = parsed.available_profiles[0].clone();
        return bind_yggdrasil_profile_via_refresh(
            net,
            db,
            vault,
            &root,
            identifier.trim(),
            &parsed.access_token,
            &parsed.client_token,
            &only,
        )
        .await;
    }

    let session_key = format!("ygg_pending:{}", Uuid::now_v7());
    let pending = PendingYggdrasilSession {
        access_token: parsed.access_token,
        client_token: parsed.client_token,
        api_root: root.clone(),
        login_identifier: identifier.trim().to_string(),
        expires_at: Instant::now() + PENDING_SESSION_TTL,
    };
    // Keep temporary multi-profile sessions strictly in memory with 5-minute TTL (zero Keyring bloat)
    store_pending_session(session_key.clone(), pending);

    Ok(YggdrasilLoginResult::NeedsProfileSelection {
        api_root: root,
        login_identifier: identifier.trim().to_string(),
        pending_session_key: session_key,
        profiles: parsed.available_profiles,
    })
}

pub async fn complete_yggdrasil_profile_selection(
    net: &NetClient,
    db: &Database,
    vault: &CredentialVault,
    pending_session_key: &str,
    profile_id: &str,
    profile_name: &str,
) -> AppResult<YggdrasilLoginResult> {
    let pending = {
        let map = pending_sessions();
        let now = Instant::now();
        map.retain(|_, v| v.expires_at > now);
        map.get(pending_session_key).map(|e| e.value().clone())
    }
    .ok_or_else(|| AppError::Auth("角色选择会话已过期，请重新登录。".to_string()))?;

    let result = bind_yggdrasil_profile_via_refresh(
        net,
        db,
        vault,
        &pending.api_root,
        &pending.login_identifier,
        &pending.access_token,
        &pending.client_token,
        &YggdrasilProfileOption {
            id: profile_id.to_string(),
            name: profile_name.to_string(),
        },
    )
    .await?;

    // Only consume the pending session AFTER refresh succeeds so transient glitches remain retryable
    pending_sessions().remove(pending_session_key);
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
async fn bind_yggdrasil_profile_via_refresh(
    net: &NetClient,
    db: &Database,
    vault: &CredentialVault,
    api_root: &str,
    identifier: &str,
    access_token: &str,
    client_token: &str,
    profile: &YggdrasilProfileOption,
) -> AppResult<YggdrasilLoginResult> {
    let payload = serde_json::json!({
        "accessToken": access_token,
        "clientToken": client_token,
        "selectedProfile": { "id": profile.id, "name": profile.name },
        "requestUser": true
    });

    let url = format!("{api_root}authserver/refresh");
    let resp = net
        .send_lan_permitted_request_with_proxy_bypass(
            YGG_HTTP_TIMEOUT,
            "绑定外置角色刷新",
            |client| client.post(&url).json(&payload),
        )
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Auth(format!(
            "绑定外置角色失败 (HTTP {})",
            resp.status().as_u16()
        )));
    }

    let refreshed: YggAuthResponse = read_ygg_json(resp, &url, "解析绑定角色响应失败").await?;

    let final_profile = refreshed
        .selected_profile
        .unwrap_or_else(|| profile.clone());
    let acc = persist_yggdrasil_account(
        db,
        vault,
        api_root,
        identifier,
        &final_profile,
        &refreshed.access_token,
        &refreshed.client_token,
    )
    .await?;

    Ok(YggdrasilLoginResult::Authenticated {
        account_id: acc.id,
        username: acc.username,
        uuid: acc.uuid,
    })
}

async fn persist_yggdrasil_account(
    db: &Database,
    vault: &CredentialVault,
    api_root: &str,
    identifier: &str,
    profile: &YggdrasilProfileOption,
    access_token: &str,
    client_token: &str,
) -> AppResult<AccountRow> {
    let clean_uuid = profile.id.replace('-', "").to_ascii_lowercase();
    let existing = db
        .find_account_by_identity("yggdrasil", &clean_uuid, Some(api_root))
        .await?;
    let row = AccountRow {
        id: existing
            .as_ref()
            .map(|e| e.id.clone())
            .unwrap_or_else(|| Uuid::now_v7().to_string()),
        account_type: "yggdrasil".to_string(),
        username: profile.name.clone(),
        uuid: clean_uuid,
        login_identifier: Some(identifier.to_string()),
        yggdrasil_api_root: Some(api_root.to_string()),
        skin_cache_path: existing.as_ref().and_then(|e| e.skin_cache_path.clone()),
        offline_skin_json: None,
        is_default: true,
        created_at: existing
            .as_ref()
            .map(|e| e.created_at)
            .unwrap_or_else(|| unix_timestamp_ms() as i64),
    };

    save_ygg_tokens_atomic(vault, &row.id, access_token, client_token).await?;
    db.upsert_account(&row).await?;
    mark_ygg_token_validated(&row.id, access_token);
    Ok(row)
}

/// Validates and refreshes a Yggdrasil account before game launch under per-account `refresh_lock`
/// and atomically returns an `AccountClaimGuard`.
/// If the skin station returns 502 / unreachable, falls back gracefully to cached token +
/// persisted `raw_metadata_json` so singleplayer remains 100% playable.
pub async fn prepare_yggdrasil_launch_token(
    net: &NetClient,
    db: &Database,
    vault: &CredentialVault,
    claims: &AccountClaimRegistry,
    account: &AccountRow,
) -> AppResult<(String, String, String, AccountClaimGuard)> {
    prepare_yggdrasil_launch_token_opts(net, db, vault, claims, account, false).await
}

/// Same as `prepare_yggdrasil_launch_token`, supporting `force_refresh = true` for 401 recovery.
pub async fn prepare_yggdrasil_launch_token_opts(
    net: &NetClient,
    db: &Database,
    vault: &CredentialVault,
    claims: &AccountClaimRegistry,
    account: &AccountRow,
    force_refresh: bool,
) -> AppResult<(String, String, String, AccountClaimGuard)> {
    let lock = claims.refresh_lock(&account.id);
    let _guard = lock.lock().await;

    let api_root = account
        .yggdrasil_api_root
        .as_deref()
        .ok_or_else(|| AppError::Auth("外置登录账号缺少皮肤站 API 地址".to_string()))?;

    let (stored_access, stored_client) = load_ygg_tokens(vault, &account.id).await?;

    // Fast SWR metadata check: reuse SQLite `yggdrasil_servers` row when < 6 hours old
    let now_ms = unix_timestamp_ms() as i64;
    let cached_server = db.get_yggdrasil_server(api_root).await?;
    let server_row = if let Some(cached) = cached_server.clone()
        && !force_refresh
        && now_ms.saturating_sub(cached.updated_at) < YGG_METADATA_FRESH_MS
    {
        if now_ms.saturating_sub(cached.updated_at) >= YGG_METADATA_BG_REFRESH_MS {
            let net_bg = net.clone();
            let db_bg = db.clone();
            let root_bg = api_root.to_string();
            tokio::spawn(async move {
                let _ = discover_and_save_yggdrasil_server(&net_bg, &db_bg, &root_bg).await;
            });
        }
        cached
    } else {
        match discover_and_save_yggdrasil_server(net, db, api_root).await {
            Ok(fresh) => fresh,
            Err(err) => {
                warn!(api_root, error = %err, "Skin server metadata refresh failed; using persisted cache");
                cached_server
                    .ok_or_else(|| AppError::Auth("外置皮肤站离线且本地无缓存元数据".to_string()))?
            }
        }
    };

    if !force_refresh && is_ygg_token_warm_validated(&account.id, &stored_access) {
        let claim = claims.claim(&account.id);
        return Ok((
            stored_access,
            api_root.to_string(),
            server_row.raw_metadata_json,
            claim,
        ));
    }

    let validate_body = serde_json::json!({
        "accessToken": stored_access.as_str(),
        "clientToken": stored_client.as_str(),
    });

    if !force_refresh {
        // Validate current token (`lan_no_redirect` so tokens are never redirected cross-origin)
        let validate_url = format!("{api_root}authserver/validate");
        match net
            .send_lan_permitted_request_with_proxy_bypass(
                YGG_HTTP_TIMEOUT,
                "验证外置登录令牌",
                |client| client.post(&validate_url).json(&validate_body),
            )
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                mark_ygg_token_validated(&account.id, &stored_access);
                let claim = claims.claim(&account.id);
                return Ok((
                    stored_access,
                    api_root.to_string(),
                    server_row.raw_metadata_json,
                    claim,
                ));
            }
            Ok(resp) if matches!(resp.status().as_u16(), 401 | 403) => {}
            Ok(_) | Err(_) => {
                // Network outage or 502: allow singleplayer launch with cached token + prefetched metadata
                warn!(
                    api_root,
                    "Skin server unreachable/5xx during validate; launching with cached token & prefetched metadata"
                );
                let claim = claims.claim(&account.id);
                return Ok((
                    stored_access,
                    api_root.to_string(),
                    server_row.raw_metadata_json,
                    claim,
                ));
            }
        }
    }

    // Silent refresh on 401/403 or explicit `force_refresh`
    let refresh_url = format!("{api_root}authserver/refresh");
    let refresh_resp = net
        .send_lan_permitted_request_with_proxy_bypass(
            YGG_HTTP_TIMEOUT,
            "刷新外置登录令牌",
            |client| client.post(&refresh_url).json(&validate_body),
        )
        .await;
    if let Ok(r) = refresh_resp
        && r.status().is_success()
        && let Ok(parsed) =
            read_ygg_json::<YggAuthResponse>(r, &refresh_url, "解析外置刷新响应失败").await
    {
        save_ygg_tokens_atomic(
            vault,
            &account.id,
            &parsed.access_token,
            &parsed.client_token,
        )
        .await?;
        mark_ygg_token_validated(&account.id, &parsed.access_token);
        if let Some(p) = parsed.selected_profile
            && p.name != account.username
        {
            let _ = db.update_account_username(&account.id, &p.name).await;
        }
        let claim = claims.claim(&account.id);
        return Ok((
            parsed.access_token,
            api_root.to_string(),
            server_row.raw_metadata_json,
            claim,
        ));
    }
    Err(AppError::Auth(
        "外置登录令牌已失效，请前往账号管理重新登录该皮肤站账号。".to_string(),
    ))
}
