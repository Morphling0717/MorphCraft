use std::time::Duration;

use core_db::{AccountRow, Database};
use core_net::NetClient;
use core_types::{AppError, AppResult, unix_timestamp_ms};
use serde::Deserialize;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use uuid::Uuid;

use crate::vault::CredentialVault;

use super::xbox_exchange::exchange_ms_to_minecraft;
use super::{
    AUTH_HTTP_TIMEOUT, MS_DEVICE_CODE_URL, MS_TOKEN_URL, MicrosoftDeviceCodeChallenge,
    MsTokenResponse, StoredMsTokens, read_auth_json, read_auth_text,
};

#[derive(Debug, Deserialize)]
struct DeviceCodeRaw {
    device_code: String,
    user_code: String,
    verification_uri: String,
    #[serde(default)]
    verification_uri_complete: Option<String>,
    expires_in: u32,
    #[serde(default = "default_poll_interval")]
    interval: u32,
    #[serde(default)]
    message: String,
}

fn default_poll_interval() -> u32 {
    5
}

#[derive(Debug, Deserialize)]
struct MsTokenError {
    error: String,
    error_description: Option<String>,
}

/// Initiates Microsoft OAuth2 Device Code flow (`XboxLive.signin offline_access`).
pub async fn start_microsoft_device_code(
    net: &NetClient,
    client_id: &str,
) -> AppResult<MicrosoftDeviceCodeChallenge> {
    let cid = client_id.trim();
    if cid.is_empty() {
        return Err(AppError::Auth(
            "当前构建未内置微软 Azure Client ID，请在账号管理页填入自定义 Client ID。".to_string(),
        ));
    }

    let resp = net
        .send_request_with_proxy_bypass(
            false,
            AUTH_HTTP_TIMEOUT,
            "请求微软设备码",
            |client| {
                client.post(MS_DEVICE_CODE_URL).form(&[
                    ("client_id", cid),
                    ("scope", "XboxLive.signin offline_access"),
                ])
            },
        )
        .await?;

    if !resp.status().is_success() {
        let body = read_auth_text(resp, "读取微软设备码错误响应")
            .await
            .unwrap_or_default();
        return Err(AppError::Auth(format!(
            "微软设备码接口返回错误（请确认 Client ID 已开启公共客户端流）：{body}"
        )));
    }

    let raw: DeviceCodeRaw = read_auth_json(resp, "解析微软设备码响应失败").await?;

    // Never append `?otc=` manually to `microsoft.com/link`: `login.live.com/oauth20_remoteconnect.srf`
    // rejects tokenless GET `?otc=` queries with a spurious "first party application" error because
    // it requires a browser POST carrying the page's anti-CSRF `PPFT` (`sFT`) flow token.
    let verification_uri_complete = raw
        .verification_uri_complete
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| raw.verification_uri.clone());

    Ok(MicrosoftDeviceCodeChallenge {
        device_code: raw.device_code,
        user_code: raw.user_code,
        verification_uri: raw.verification_uri,
        verification_uri_complete,
        expires_in_sec: raw.expires_in,
        interval_sec: raw.interval.max(3),
        message: raw.message,
    })
}

/// Polls Microsoft OAuth2 token endpoint until user authorizes device code, then runs full
/// `XBL -> XSTS -> MC login -> GET /entitlements/mcstore (XGP activation!) -> /minecraft/profile`.
#[allow(clippy::too_many_arguments)]
pub async fn poll_and_complete_microsoft_login(
    net: &NetClient,
    db: &Database,
    vault: &CredentialVault,
    client_id: &str,
    device_code: &str,
    interval_sec: u32,
    expires_in_sec: u32,
    cancel_token: CancellationToken,
) -> AppResult<AccountRow> {
    let deadline =
        tokio::time::Instant::now() + Duration::from_secs(u64::from(expires_in_sec.min(900)));
    let mut poll_interval = Duration::from_secs(u64::from(interval_sec.max(3)));
    let mut consecutive_net_errors: u32 = 0;

    let ms_tokens = loop {
        if cancel_token.is_cancelled() {
            return Err(AppError::Canceled);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(AppError::Auth(
                "微软设备码登录已超时，请重新获取验证码。".to_string(),
            ));
        }

        tokio::select! {
            _ = cancel_token.cancelled() => return Err(AppError::Canceled),
            _ = tokio::time::sleep(poll_interval) => {}
        }

        let cid_trim = client_id.trim();
        let send_fut = net.send_request_with_proxy_bypass(
            false,
            AUTH_HTTP_TIMEOUT,
            "轮询微软登录状态",
            |client| {
                client.post(MS_TOKEN_URL).form(&[
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("client_id", cid_trim),
                    ("device_code", device_code),
                ])
            },
        );

        let resp_res = tokio::select! {
            _ = cancel_token.cancelled() => return Err(AppError::Canceled),
            r = send_fut => r,
        };

        let resp = match resp_res {
            Ok(r) => {
                consecutive_net_errors = 0;
                r
            }
            Err(e) => {
                consecutive_net_errors += 1;
                if consecutive_net_errors <= 3 {
                    warn!(
                        attempt = consecutive_net_errors,
                        error = %e,
                        "Transient network error during Microsoft device-code poll; retrying next interval"
                    );
                    continue;
                }
                return Err(e);
            }
        };

        if resp.status().is_success() {
            let parsed: MsTokenResponse = read_auth_json(resp, "解析微软令牌失败").await?;
            break parsed;
        }

        let err_body = read_auth_text(resp, "读取微软轮询错误响应")
            .await
            .unwrap_or_default();
        if let Ok(err) = serde_json::from_str::<MsTokenError>(&err_body) {
            match err.error.as_str() {
                "authorization_pending" => continue,
                "slow_down" => {
                    poll_interval += Duration::from_secs(5);
                    continue;
                }
                "authorization_declined" => {
                    return Err(AppError::Auth("你已取消本次微软账号授权。".to_string()));
                }
                "expired_token" => {
                    return Err(AppError::Auth("设备码已过期，请重新获取。".to_string()));
                }
                other => {
                    return Err(AppError::Auth(format!(
                        "微软认证拒绝 ({other}): {}",
                        err.error_description.unwrap_or_default()
                    )));
                }
            }
        }
        return Err(AppError::Auth(format!("微软令牌轮询异常：{err_body}")));
    };

    if cancel_token.is_cancelled() {
        return Err(AppError::Canceled);
    }

    let refresh_token = ms_tokens.refresh_token.unwrap_or_default();
    let mc_session =
        exchange_ms_to_minecraft(net, &ms_tokens.access_token, Some(&cancel_token)).await?;

    // Reuse existing AccountRow.id on re-login so instance `bound_account_id` never breaks
    let existing = db
        .find_account_by_identity("microsoft", &mc_session.profile_uuid, None)
        .await?;
    let account_id = existing
        .as_ref()
        .map(|e| e.id.clone())
        .unwrap_or_else(|| Uuid::now_v7().to_string());

    let row = AccountRow {
        id: account_id,
        account_type: "microsoft".to_string(),
        username: mc_session.profile_name,
        uuid: mc_session.profile_uuid,
        login_identifier: None,
        yggdrasil_api_root: None,
        skin_cache_path: existing.as_ref().and_then(|e| e.skin_cache_path.clone()),
        offline_skin_json: None,
        is_default: true,
        created_at: existing
            .as_ref()
            .map(|e| e.created_at)
            .unwrap_or_else(|| unix_timestamp_ms() as i64),
    };

    let stored = StoredMsTokens {
        ms_refresh_token: refresh_token,
        mc_access_token: mc_session.mc_access_token,
        mc_expires_at_ms: unix_timestamp_ms() + mc_session.expires_in_sec * 1000,
    };
    vault
        .set_secret_async(
            &format!("ms_tokens:{}", row.id),
            &serde_json::to_string(&stored)?,
        )
        .await?;
    db.upsert_account(&row).await?;
    info!(username = %row.username, id = %row.id, "Microsoft account authenticated and saved");
    Ok(row)
}

/// Exchanges a stored Microsoft OAuth2 `refresh_token` for a fresh access token (and rotated refresh token).
pub(super) async fn exchange_refresh_token(
    net: &NetClient,
    client_id: &str,
    refresh_token: &str,
) -> AppResult<MsTokenResponse> {
    let resp = net
        .send_request_with_proxy_bypass(
            false,
            AUTH_HTTP_TIMEOUT,
            "静默刷新微软令牌",
            |client| {
                client.post(MS_TOKEN_URL).form(&[
                    ("grant_type", "refresh_token"),
                    ("client_id", client_id),
                    ("refresh_token", refresh_token),
                    ("scope", "XboxLive.signin offline_access"),
                ])
            },
        )
        .await?;

    let status = resp.status();
    if status.is_server_error() || status.as_u16() == 429 {
        return Err(AppError::Network {
            context: "静默刷新微软令牌".to_string(),
            detail: format!("微软认证服务器暂时繁忙或异常 (HTTP {})", status.as_u16()),
        });
    }
    if !status.is_success() {
        return Err(AppError::Auth(
            "微软授权已失效，请在账号管理中重新登录。".to_string(),
        ));
    }

    read_auth_json(resp, "解析刷新后的微软令牌失败").await
}
