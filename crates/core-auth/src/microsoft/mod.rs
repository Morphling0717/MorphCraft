pub mod oauth_flow;
pub mod xbox_exchange;

use std::time::Duration;

use core_net::read_bounded_bytes;
use core_types::{AppError, AppResult};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use specta::Type;

pub use oauth_flow::{poll_and_complete_microsoft_login, start_microsoft_device_code};
pub use xbox_exchange::{
    diagnose_xsts_error, parse_xsts_error_code, prepare_microsoft_launch_token,
    prepare_microsoft_launch_token_opts, response_has_java_mc_license,
};

pub(crate) const AUTH_HTTP_TIMEOUT: Duration = Duration::from_secs(15);
pub(crate) const MAX_AUTH_RESPONSE_BYTES: usize = 1024 * 1024;

pub(crate) const MS_DEVICE_CODE_URL: &str =
    "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
pub(crate) const MS_TOKEN_URL: &str =
    "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
pub(crate) const XBL_AUTH_URL: &str = "https://user.auth.xboxlive.com/user/authenticate";
pub(crate) const XSTS_AUTH_URL: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
pub(crate) const MC_LAUNCHER_LOGIN_URL: &str = "https://api.minecraftservices.com/launcher/login";
pub(crate) const MC_XBOX_LOGIN_URL: &str =
    "https://api.minecraftservices.com/authentication/login_with_xbox";
pub(crate) const MC_ENTITLEMENTS_MCSTORE_URL: &str =
    "https://api.minecraftservices.com/entitlements/mcstore";
pub(crate) const MC_ENTITLEMENTS_LICENSE_URL: &str =
    "https://api.minecraftservices.com/entitlements/license";
pub(crate) const MC_PROFILE_URL: &str = "https://api.minecraftservices.com/minecraft/profile";

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MicrosoftDeviceCodeChallenge {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in_sec: u32,
    pub interval_sec: u32,
    pub message: String,
}

#[derive(Deserialize)]
pub(crate) struct MsTokenResponse {
    pub(crate) access_token: String,
    pub(crate) refresh_token: Option<String>,
}

impl std::fmt::Debug for MsTokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MsTokenResponse")
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct StoredMsTokens {
    pub(crate) ms_refresh_token: String,
    pub(crate) mc_access_token: String,
    pub(crate) mc_expires_at_ms: u64,
}

impl std::fmt::Debug for StoredMsTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredMsTokens")
            .field("ms_refresh_token", &"[REDACTED]")
            .field("mc_access_token", &"[REDACTED]")
            .field("mc_expires_at_ms", &self.mc_expires_at_ms)
            .finish()
    }
}

pub(crate) async fn read_auth_text(resp: reqwest::Response, ctx: &str) -> AppResult<String> {
    let bytes = read_bounded_bytes(resp, MAX_AUTH_RESPONSE_BYTES, AUTH_HTTP_TIMEOUT, ctx).await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub(crate) async fn read_auth_json<T: DeserializeOwned>(
    resp: reqwest::Response,
    ctx: &str,
) -> AppResult<T> {
    let bytes = read_bounded_bytes(resp, MAX_AUTH_RESPONSE_BYTES, AUTH_HTTP_TIMEOUT, ctx).await?;
    serde_json::from_slice(&bytes).map_err(|e| AppError::Auth(format!("{ctx}: {e}")))
}
