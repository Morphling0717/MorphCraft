use std::path::PathBuf;

use crate::mirror::{CandidateUrl, MirrorPreference, build_candidate_urls};

/// Fast-path in-memory streaming hash threshold (2 MiB).
/// Avoids `.tmp` churn and triple Windows Defender scans for 98%+ of Minecraft Assets & Libraries.
pub const IN_MEMORY_FAST_PATH_MAX_BYTES: u64 = 2 * 1024 * 1024;
/// Hard upper bound for JSON / text control-plane responses (16 MiB) to prevent OOM on hostile responses.
pub const MAX_METADATA_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
/// Fallback upper bound (2 GiB) when a binary download has no declared `expected_size`.
pub const MAX_UNBOUNDED_DOWNLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpectedHash {
    Sha1(String),
    Sha256(String),
    Sha512(String),
}

/// Custom HTTP request header for platform API calls.
/// When `official_only` is true, the header (such as CurseForge `x-api-key`) is attached ONLY
/// to `UpstreamPool::Official` requests and never leaked to third-party mirrors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestHeader {
    pub name: String,
    pub value: String,
    pub official_only: bool,
}

impl RequestHeader {
    pub fn always(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            official_only: false,
        }
    }

    pub fn official_only(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            official_only: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DownloadRequest {
    pub candidates: Vec<CandidateUrl>,
    pub destination: PathBuf,
    pub expected_hash: Option<ExpectedHash>,
    pub expected_size: Option<u64>,
    pub is_long_tail: bool,
}

impl DownloadRequest {
    pub fn from_official(
        official_url: &str,
        pref: MirrorPreference,
        destination: PathBuf,
        expected_hash: Option<ExpectedHash>,
        expected_size: Option<u64>,
    ) -> Self {
        Self {
            candidates: build_candidate_urls(official_url, pref),
            destination,
            expected_hash,
            expected_size,
            is_long_tail: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataVerdict {
    Accept,
    /// Mirror returned HTTP 200 valid JSON but does not yet contain a newly released snapshot/version.
    /// Signals hedged fetcher to pierce through to official without penalizing mirror health.
    StaleMirrorNotSynced,
}
