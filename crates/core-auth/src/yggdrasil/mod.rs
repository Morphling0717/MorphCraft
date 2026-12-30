pub mod agent_jar;
pub mod auth_flow;
pub mod discovery;
pub mod springboard;
pub mod ssrf;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use specta::Type;

pub use agent_jar::{
    build_authlib_injector_download_candidates,
    build_authlib_injector_download_candidates_with_pref, build_authlib_injector_jvm_args,
    build_authlib_injector_metadata_candidates, ensure_authlib_injector_jar,
    find_latest_local_authlib_jar,
};
pub use auth_flow::{
    authenticate_yggdrasil, complete_yggdrasil_profile_selection, prepare_yggdrasil_launch_token,
    prepare_yggdrasil_launch_token_opts,
};
pub use discovery::discover_and_save_yggdrasil_server;
pub use ssrf::{normalize_api_root, parse_authlib_dnd_uri};

pub const LITTLESKIN_API_ROOT: &str = "https://littleskin.cn/api/yggdrasil/";

pub(crate) const YGG_HTTP_TIMEOUT: Duration = Duration::from_secs(15);
pub(crate) const YGG_MAX_BODY_BYTES: usize = 1024 * 1024;
pub(crate) const YGG_MAX_METADATA_BYTES: usize = 256 * 1024;
pub(crate) const YGG_MAX_REDIRECT_HOPS: usize = 5;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct YggdrasilProfileOption {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "state"
)]
pub enum YggdrasilLoginResult {
    Authenticated {
        account_id: String,
        username: String,
        uuid: String,
    },
    NeedsProfileSelection {
        api_root: String,
        login_identifier: String,
        pending_session_key: String,
        profiles: Vec<YggdrasilProfileOption>,
    },
}
