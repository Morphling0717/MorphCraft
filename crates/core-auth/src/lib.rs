//! `core-auth`: Dual-mode encrypted credential vault, offline UUIDv3 accounts,
//! Microsoft OAuth2 (Device Code + XGP activation + ClaimAccount shield),
//! and Yggdrasil / `authlib-injector` prefetched metadata authentication.

pub mod claim_lock;
pub mod microsoft;
pub mod offline;
pub mod vault;
pub mod yggdrasil;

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
