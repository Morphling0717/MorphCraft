//! `core-auth`: Dual-mode encrypted credential vault, offline UUIDv3 accounts,
//! Microsoft OAuth2 (Device Code + XGP activation + ClaimAccount shield),
//! and Yggdrasil / `authlib-injector` prefetched metadata authentication.

pub mod claim_lock;
pub mod microsoft;
pub mod offline;
pub mod vault;
pub mod yggdrasil;

use std::path::Path;

use core_db::{AccountRow, Database};
use core_net::NetClient;
use core_types::{AppResult, unix_timestamp_ms};

pub use claim_lock::{AccountClaimGuard, AccountClaimRegistry};
pub use microsoft::{
    MicrosoftDeviceCodeChallenge, diagnose_xsts_error, poll_and_complete_microsoft_login,
    prepare_microsoft_launch_token, prepare_microsoft_launch_token_opts,
    start_microsoft_device_code,
};
pub use offline::{create_offline_account, offline_player_uuid_hex};
pub use vault::CredentialVault;
pub use yggdrasil::{
    LITTLESKIN_API_ROOT, YggdrasilLoginResult, YggdrasilProfileOption, authenticate_yggdrasil,
    build_authlib_injector_jvm_args, complete_yggdrasil_profile_selection,
    discover_and_save_yggdrasil_server, ensure_authlib_injector_jar, normalize_api_root,
    parse_authlib_dnd_uri, prepare_yggdrasil_launch_token, prepare_yggdrasil_launch_token_opts,
};

/// Background idle prewarmer that moves `400 ~ 2,500 ms` of Microsoft OAuth refresh or Yggdrasil
/// validation / `authlib-injector` checks completely off the "Launch Game" click path:
/// - Microsoft: proactively rotates tokens with `< 15 min` remaining TTL when the account is idle;
/// - Yggdrasil: ensures `authlib-injector` JAR is staged and warms the 15-minute validate cache.
pub async fn prewarm_account_launch_readiness(
    net: &NetClient,
    db: &Database,
    vault: &CredentialVault,
    claims: &AccountClaimRegistry,
    store_libraries_dir: &Path,
    ms_client_id: Option<&str>,
    account: &AccountRow,
) -> AppResult<()> {
    if claims.is_in_use(&account.id) {
        return Ok(());
    }
    match account.account_type.as_str() {
        "microsoft" => {
            #[derive(serde::Deserialize)]
            struct MsExpiryProbe {
                mc_expires_at_ms: u64,
            }
            let key = format!("ms_tokens:{}", account.id);
            if let Ok(Some(raw)) = vault.get_secret_async(&key).await
                && let Ok(probe) = serde_json::from_str::<MsExpiryProbe>(raw.as_str())
                && probe.mc_expires_at_ms <= unix_timestamp_ms() + 15 * 60 * 1000
                && ms_client_id.map(str::trim).is_some_and(|s| !s.is_empty())
            {
                let (_tok, guard) = prepare_microsoft_launch_token_opts(
                    net,
                    db,
                    vault,
                    claims,
                    ms_client_id,
                    account,
                    true,
                )
                .await?;
                drop(guard);
            }
        }
        "yggdrasil" => {
            let _ = ensure_authlib_injector_jar(net, store_libraries_dir).await;
            let (_tok, _root, _meta, guard) =
                prepare_yggdrasil_launch_token_opts(net, db, vault, claims, account, false).await?;
            drop(guard);
        }
        _ => {}
    }
    Ok(())
}
