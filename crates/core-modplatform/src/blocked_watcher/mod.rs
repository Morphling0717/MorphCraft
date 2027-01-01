mod capture_callback;
mod session_mutator;
mod session_registry;
mod tier12_resolver;

use std::path::Path;
use std::sync::Arc;

use core_db::CasBlobRow;
use core_types::AppResult;

use crate::models::BlockedDownloadSessionDto;

pub use self::capture_callback::make_instance_capture_callback;
pub use self::session_registry::BlockedDownloadRegistry;
pub use self::tier12_resolver::{
    ResolvedBlockedBlob, Tier12ResolutionReport, resolve_blocked_files_tier1_and_2,
};

/// Callback invoked automatically when a blocked download session captures a verified file.
pub type BlockedCaptureCallback = Arc<
    dyn Fn(BlockedFileSpec, CasBlobRow) -> futures_util::future::BoxFuture<'static, AppResult<()>>
        + Send
        + Sync,
>;

/// Push notification hook invoked whenever any active blocked download session starts,
/// captures an item, updates status, finishes, or cancels.
pub type BlockedSessionChangeHook = Arc<dyn Fn(BlockedDownloadSessionDto) + Send + Sync>;

/// Metadata describing a CurseForge file whose `downloadUrl` was null (third-party distribution disabled).
#[derive(Debug, Clone)]
pub struct BlockedFileSpec {
    pub key: String,
    pub project_id: String,
    pub file_id: String,
    pub file_name: String,
    pub upstream_file_name: String,
    pub expected_size: u64,
    pub expected_sha1: Option<String>,
    pub expected_md5: Option<String>,
    pub murmur2: Option<u32>,
    pub download_page_url: String,
    pub target_relative_path: String,
    pub origin: String,
    pub target_enabled: bool,
    pub is_root: bool,
    pub replace_old_relative_path: Option<String>,
}

pub(super) fn valid_hex_hash(raw: Option<&str>, expected_len: usize) -> Option<String> {
    raw.map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() == expected_len && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn is_browser_temp_download(path: &Path) -> bool {
    let lower = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    lower.ends_with(".crdownload")
        || lower.ends_with(".part")
        || lower.ends_with(".tmp")
        || lower.ends_with(".opdownload")
        || lower.ends_with(".download")
        || lower.starts_with('.')
}
