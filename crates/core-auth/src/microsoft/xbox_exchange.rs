use core_db::{AccountRow, Database};
use core_net::NetClient;
use core_types::{AppError, AppResult, unix_timestamp_ms};
use serde::Deserialize;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::claim_lock::{AccountClaimGuard, AccountClaimRegistry};
use crate::vault::CredentialVault;

use super::oauth_flow::exchange_refresh_token;
use super::{
    AUTH_HTTP_TIMEOUT, MC_ENTITLEMENTS_LICENSE_URL, MC_ENTITLEMENTS_MCSTORE_URL,
    MC_LAUNCHER_LOGIN_URL, MC_PROFILE_URL, MC_XBOX_LOGIN_URL, StoredMsTokens, XBL_AUTH_URL,
    XSTS_AUTH_URL, read_auth_json, read_auth_text,
};

pub(super) struct McSession {
    pub(super) mc_access_token: String,
    pub(super) expires_in_sec: u64,
    pub(super) profile_uuid: String,
    pub(super) profile_name: String,
}

#[derive(Debug, Deserialize)]
struct XblResponse {
    #[serde(rename = "Token")]
    token: String,
    #[serde(rename = "DisplayClaims")]
    display_claims: XblClaims,
}

#[derive(Debug, Deserialize)]
struct XblClaims {
    xui: Vec<XblXui>,
}

#[derive(Debug, Deserialize)]
struct XblXui {
    uhs: String,
}

#[derive(Debug, Deserialize)]
struct XstsError {
    #[serde(
        rename = "XErr",
        default,
        deserialize_with = "deserialize_opt_u64_lenient"
    )]
    x_err: Option<u64>,
}

fn deserialize_opt_u64_lenient<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val: Option<serde_json::Value> = Option::deserialize(deserializer)?;
    Ok(match val {
        Some(serde_json::Value::Number(n)) => n.as_u64(),
        Some(serde_json::Value::String(s)) => s.trim().parse::<u64>().ok(),
        _ => None,
    })
}

/// Parses an XSTS JSON error payload and extracts numeric or string `XErr`.
pub fn parse_xsts_error_code(body: &str) -> Option<u64> {
    serde_json::from_str::<XstsError>(body)
        .ok()
        .and_then(|e| e.x_err)
}

#[derive(Debug, Deserialize)]
struct McLoginResp {
    access_token: String,
    #[serde(default = "default_mc_expires")]
    expires_in: u64,
}

fn default_mc_expires() -> u64 {
    86400
}

#[derive(Debug, Deserialize)]
struct McProfileResp {
    id: String,
    name: String,
}

#[derive(Debug, Deserialize)]
struct EntitlementsLicenseResp {
    #[serde(default)]
    items: Vec<EntitlementItem>,
}

#[derive(Debug, Deserialize)]
struct EntitlementItem {
    #[serde(default)]
    name: String,
}

/// Prepares a valid Minecraft access token for launching AND atomically acquires the
/// `AccountClaimGuard` before releasing `refresh_lock`, closing the dual-launch refresh race window.
pub async fn prepare_microsoft_launch_token(
    net: &NetClient,
    db: &Database,
    vault: &CredentialVault,
    claims: &AccountClaimRegistry,
    client_id: Option<&str>,
    account: &AccountRow,
) -> AppResult<(String, AccountClaimGuard)> {
    prepare_microsoft_launch_token_opts(net, db, vault, claims, client_id, account, false).await
}

/// Same as `prepare_microsoft_launch_token`, allowing `force_refresh = true` (used by 401
/// crash recovery to force-exchange a fresh Minecraft session token even when local expiry
/// timestamp has not elapsed yet).
pub async fn prepare_microsoft_launch_token_opts(
    net: &NetClient,
    db: &Database,
    vault: &CredentialVault,
    claims: &AccountClaimRegistry,
    client_id: Option<&str>,
    account: &AccountRow,
    force_refresh: bool,
) -> AppResult<(String, AccountClaimGuard)> {
    let lock = claims.refresh_lock(&account.id);
    let _guard = lock.lock().await;

    let key = format!("ms_tokens:{}", account.id);
    let raw = vault
        .get_secret_async(&key)
        .await?
        .ok_or_else(|| AppError::Auth("微软账号本地令牌已丢失，请重新登录。".to_string()))?;
    let stored: StoredMsTokens = serde_json::from_str(raw.as_str())?;

    let now = unix_timestamp_ms();
    // Suppress rotation when token still has > 5 min validity OR another running instance holds a ClaimAccount lock
    if !force_refresh
        && (stored.mc_expires_at_ms > now + 5 * 60 * 1000
            || (claims.is_in_use(&account.id) && stored.mc_expires_at_ms > now + 30 * 1000))
    {
        let claim = claims.claim(&account.id);
        return Ok((stored.mc_access_token, claim));
    }

    let cid = client_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::Auth(
                "微软令牌已过期且未配置 Client ID，请在账号管理中配置后重新登录。".to_string(),
            )
        })?;

    if stored.ms_refresh_token.is_empty() {
        return Err(AppError::Auth(
            "缺少微软 Refresh Token，请重新登录正版账号。".to_string(),
        ));
    }

    let refreshed = exchange_refresh_token(net, cid, stored.ms_refresh_token.as_str()).await?;
    let next_refresh = refreshed
        .refresh_token
        .unwrap_or_else(|| stored.ms_refresh_token.clone());

    // Persist the rotated `refresh_token` IMMEDIATELY before running the 5-step Xbox/MC chain
    // so a transient Xbox failure never loses the single-use rotated refresh token!
    if next_refresh != stored.ms_refresh_token {
        let rotated_only = StoredMsTokens {
            ms_refresh_token: next_refresh.clone(),
            mc_access_token: stored.mc_access_token.clone(),
            mc_expires_at_ms: stored.mc_expires_at_ms,
        };
        vault
            .set_secret_async(&key, &serde_json::to_string(&rotated_only)?)
            .await?;
    }

    let mc_session = exchange_ms_to_minecraft(net, &refreshed.access_token, None).await?;
    let next_stored = StoredMsTokens {
        ms_refresh_token: next_refresh,
        mc_access_token: mc_session.mc_access_token.clone(),
        mc_expires_at_ms: unix_timestamp_ms() + mc_session.expires_in_sec * 1000,
    };
    vault
        .set_secret_async(&key, &serde_json::to_string(&next_stored)?)
        .await?;
    if mc_session.profile_name != account.username {
        let _ = db
            .update_account_username(&account.id, &mc_session.profile_name)
            .await;
    }

    let claim = claims.claim(&account.id);
    Ok((mc_session.mc_access_token, claim))
}

async fn run_cancellable<T, Fut>(cancel_token: Option<&CancellationToken>, fut: Fut) -> AppResult<T>
where
    Fut: std::future::Future<Output = AppResult<T>>,
{
    if let Some(tok) = cancel_token {
        tokio::select! {
            biased;
            () = tok.cancelled() => Err(AppError::Canceled),
            res = fut => res,
        }
    } else {
        fut.await
    }
}

pub(super) async fn exchange_ms_to_minecraft(
    net: &NetClient,
    ms_access_token: &str,
    cancel_token: Option<&CancellationToken>,
) -> AppResult<McSession> {
    // 1. Xbox Live Authenticate (`d=` RPS ticket)
    let xbl_payload = serde_json::json!({
        "Properties": {
            "AuthMethod": "RPS",
            "SiteName": "user.auth.xboxlive.com",
            "RpsTicket": format!("d={ms_access_token}")
        },
        "RelyingParty": "http://auth.xboxlive.com",
        "TokenType": "JWT"
    });
    let xbl_resp = run_cancellable(
        cancel_token,
        net.send_request_with_proxy_bypass(
            false,
            AUTH_HTTP_TIMEOUT,
            "连接 Xbox Live 认证服务",
            |client| {
                client
                    .post(XBL_AUTH_URL)
                    .header("Accept", "application/json")
                    .header("x-xbl-contract-version", "1")
                    .json(&xbl_payload)
            },
        ),
    )
    .await?;
    if !xbl_resp.status().is_success() {
        return Err(AppError::Auth(format!(
            "Xbox Live 认证被拒 (HTTP {})：若网页使用了免密验证码登录，建议改用密码登录微软账号后重试。",
            xbl_resp.status().as_u16()
        )));
    }
    let xbl: XblResponse = read_auth_json(xbl_resp, "解析 XBL 响应失败").await?;
    let uhs = xbl
        .display_claims
        .xui
        .first()
        .map(|x| x.uhs.clone())
        .ok_or_else(|| AppError::Auth("Xbox Live 响应缺少 userhash (uhs)".to_string()))?;

    // 2. XSTS Authorize
    let xsts_payload = serde_json::json!({
        "Properties": {
            "SandboxId": "RETAIL",
            "UserTokens": [xbl.token]
        },
        "RelyingParty": "rp://api.minecraftservices.com/",
        "TokenType": "JWT"
    });
    let xsts_resp = run_cancellable(
        cancel_token,
        net.send_request_with_proxy_bypass(
            false,
            AUTH_HTTP_TIMEOUT,
            "连接 XSTS 授权服务",
            |client| {
                client
                    .post(XSTS_AUTH_URL)
                    .header("Accept", "application/json")
                    .header("x-xbl-contract-version", "1")
                    .json(&xsts_payload)
            },
        ),
    )
    .await?;
    if !xsts_resp.status().is_success() {
        let body = read_auth_text(xsts_resp, "读取 XSTS 错误响应")
            .await
            .unwrap_or_default();
        if let Ok(err) = serde_json::from_str::<XstsError>(&body) {
            return Err(AppError::Auth(diagnose_xsts_error(err.x_err)));
        }
        return Err(AppError::Auth(format!("XSTS 授权失败：{body}")));
    }
    let xsts: XblResponse = read_auth_json(xsts_resp, "解析 XSTS 响应失败").await?;

    // 3. Minecraft Services Login: try modern `/launcher/login` (`PC_LAUNCHER`, PrismLauncher) first,
    //    then fall back to `/authentication/login_with_xbox` (HMCL) if non-2xx.
    let xtoken_value = format!("XBL3.0 x={uhs};{}", xsts.token);
    let launcher_payload = serde_json::json!({
        "xtoken": xtoken_value,
        "platform": "PC_LAUNCHER"
    });
    let launcher_resp = run_cancellable(
        cancel_token,
        net.send_request_with_proxy_bypass(
            false,
            AUTH_HTTP_TIMEOUT,
            "连接 Minecraft 启动器正版认证服务",
            |client| {
                client
                    .post(MC_LAUNCHER_LOGIN_URL)
                    .header("Accept", "application/json")
                    .json(&launcher_payload)
            },
        ),
    )
    .await?;

    let mc_login: McLoginResp = if launcher_resp.status().is_success() {
        read_auth_json(launcher_resp, "解析 Minecraft 令牌失败").await?
    } else {
        let launcher_code = launcher_resp.status().as_u16();
        let launcher_body = read_auth_text(launcher_resp, "读取 launcher/login 错误响应")
            .await
            .unwrap_or_default();

        let mc_login_payload = serde_json::json!({
            "identityToken": format!("XBL3.0 x={uhs};{}", xsts.token)
        });
        let mc_login_resp = run_cancellable(
            cancel_token,
            net.send_request_with_proxy_bypass(
                false,
                AUTH_HTTP_TIMEOUT,
                "连接 Minecraft 正版认证服务",
                |client| {
                    client
                        .post(MC_XBOX_LOGIN_URL)
                        .header("Accept", "application/json")
                        .json(&mc_login_payload)
                },
            ),
        )
        .await?;

        if mc_login_resp.status().is_success() {
            read_auth_json(mc_login_resp, "解析 Minecraft 令牌失败").await?
        } else {
            let code = mc_login_resp.status().as_u16();
            let body = read_auth_text(mc_login_resp, "读取 login_with_xbox 错误响应")
                .await
                .unwrap_or_default();
            warn!(
                launcher_status = launcher_code,
                launcher_body = %launcher_body,
                xbox_login_status = code,
                xbox_login_body = %body,
                "Minecraft Services rejected Xbox/XSTS token exchange"
            );

            let combined = format!("{launcher_body} {body}");
            let combined_lower = combined.to_ascii_lowercase();
            if combined_lower.contains("the request is blocked")
                || combined_lower.contains("azure front door")
                || combined_lower.contains("<html")
            {
                return Err(AppError::Auth(format!(
                    "Minecraft 认证网关拦截了当前网络请求 (HTTP {code} WAF Blocked)：常见于代理/加速器出口 IP 被微软风控，请尝试关闭或切换代理节点后重试。"
                )));
            }
            if combined_lower.contains("invalid app registration")
                || (code == 403 && launcher_code == 403)
            {
                let snippet: String = body.trim().chars().take(180).collect();
                return Err(AppError::Auth(format!(
                    "Mojang 生产网关暂未放行该 Client ID (HTTP {code})：如果你刚收到 Mojang Enforcement 的审核通过邮件，微软后台将白名单同步部署到全球 api.minecraftservices.com 节点通常需要数小时至 1~2 个工作日（服务端原始响应：{snippet}）。"
                )));
            }
            let snippet: String = body.trim().chars().take(180).collect();
            return Err(AppError::Auth(format!(
                "Minecraft 正版认证失败 (HTTP {code})：{snippet}"
            )));
        }
    };

    // 4. MANDATORY: `GET /entitlements/mcstore` BEFORE `/minecraft/profile` to activate XGP licenses (HMCL #2979!)
    let mcstore_res = run_cancellable(
        cancel_token,
        net.send_request_with_proxy_bypass(
            false,
            AUTH_HTTP_TIMEOUT,
            "激活 XGP/正版许可证",
            |client| {
                client
                    .get(MC_ENTITLEMENTS_MCSTORE_URL)
                    .bearer_auth(&mc_login.access_token)
            },
        ),
    )
    .await;
    if let Err(AppError::Canceled) = mcstore_res {
        return Err(AppError::Canceled);
    }
    if let Err(err) = mcstore_res {
        warn!(error = %err, "Pre-profile /entitlements/mcstore call failed; continuing to profile check");
    }

    // 5. Fetch Minecraft Profile (with `/entitlements/license` exact JSON diagnosis on 404)
    let profile_resp = run_cancellable(
        cancel_token,
        net.send_request_with_proxy_bypass(
            false,
            AUTH_HTTP_TIMEOUT,
            "获取 Minecraft 正版游戏档案",
            |client| {
                client
                    .get(MC_PROFILE_URL)
                    .bearer_auth(&mc_login.access_token)
            },
        ),
    )
    .await?;

    if profile_resp.status().as_u16() == 404 {
        let has_license = check_has_mc_license(net, &mc_login.access_token).await;
        if has_license {
            return Err(AppError::Auth(
                "检测到你的微软账号已拥有 Minecraft 正版 / XGP 会员，但尚未创建游戏角色名！请先访问 minecraft.net 设置一个游戏 ID 后重试。".to_string(),
            ));
        }
        return Err(AppError::Auth(
            "此微软账号尚未购买 Minecraft Java 版（也没有有效的 PC Game Pass 订阅）。".to_string(),
        ));
    }

    if !profile_resp.status().is_success() {
        return Err(AppError::Auth(format!(
            "获取 Minecraft 游戏档案失败 (HTTP {})",
            profile_resp.status().as_u16()
        )));
    }

    let profile: McProfileResp = read_auth_json(profile_resp, "解析 Minecraft 档案失败").await?;

    Ok(McSession {
        mc_access_token: mc_login.access_token,
        expires_in_sec: mc_login.expires_in,
        profile_uuid: profile.id.replace('-', "").to_ascii_lowercase(),
        profile_name: profile.name,
    })
}

/// Strictly verifies Java Edition entitlement (`"game_minecraft"` or `"product_minecraft"`)
/// via structured JSON parsing so Bedrock-only items (`"game_minecraft_bedrock"`) are rejected.
pub fn response_has_java_mc_license(body: &str) -> bool {
    let Ok(parsed) = serde_json::from_str::<EntitlementsLicenseResp>(body) else {
        return false;
    };
    parsed
        .items
        .iter()
        .any(|it| it.name == "game_minecraft" || it.name == "product_minecraft")
}

async fn check_has_mc_license(net: &NetClient, mc_token: &str) -> bool {
    let Ok(resp) = net
        .send_request_with_proxy_bypass(
            false,
            AUTH_HTTP_TIMEOUT,
            "查询正版许可证",
            |client| {
                client
                    .get(MC_ENTITLEMENTS_LICENSE_URL)
                    .bearer_auth(mc_token)
            },
        )
        .await
    else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    let body = read_auth_text(resp, "读取正版许可证响应")
        .await
        .unwrap_or_default();
    response_has_java_mc_license(&body)
}

pub fn diagnose_xsts_error(code: Option<u64>) -> String {
    match code {
        Some(2148916227) => {
            "此 Xbox 账号当前已被封禁（错误码 2148916227），请前往 Xbox 官网查看申诉状态。".to_string()
        }
        Some(2148916232) => {
            "此未成年人 Xbox 账号缺少家长授权同意（错误码 2148916232），请由家长账号在微软家庭组中批准后重试。".to_string()
        }
        Some(2148916233) => {
            "此微软账号尚未创建 Xbox 玩家档案（错误码 2148916233），请先登录 xbox.com 创建 Xbox 昵称后重试。".to_string()
        }
        Some(2148916234) => {
            "此微软账号尚未同意新版 Xbox 服务条款（错误码 2148916234），请先登录 xbox.com 确认条款后重试。".to_string()
        }
        Some(2148916235) => {
            "当前微软账号所属国家/地区暂不支持 Xbox Live（错误码 2148916235）。".to_string()
        }
        Some(2148916236 | 2148916237) => {
            "该账号需要在 Xbox 官网完成成人身份核验（错误码 2148916236/2148916237）。".to_string()
        }
        Some(2148916238) => {
            "该账号属于未满 18 周岁的未成年人账号（错误码 2148916238），需由家长将其加入微软家庭组并开启 Xbox 联机权限。".to_string()
        }
        Some(2148916262) => {
            "此微软账号因异常安全风险被临时锁定（错误码 2148916262），请先登录 account.microsoft.com 完成安全验证。".to_string()
        }
        Some(other) => format!("Xbox XSTS 授权失败（错误码 {other}）。"),
        None => "Xbox XSTS 授权失败（未知错误码）。".to_string(),
    }
}
