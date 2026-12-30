mod metadata_json;
mod platform_api;
mod singleflight;
mod stream_commit;
mod transfer;
mod transport;
mod types;
mod verify;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use core_types::{AppResult, NetworkProxyConfig};
use dashmap::DashMap;
use tokio::sync::broadcast;

use crate::breaker::{PoolGateManager, PoolHealthSnapshot};
use crate::mirror::{CandidateUrl, MirrorPreference};
use crate::proxy::HttpClientPair;
use crate::stall_reader::GlobalBandwidthTracker;

use self::singleflight::SingleflightOutcome;

pub use self::types::{
    DownloadRequest, ExpectedHash, IN_MEMORY_FAST_PATH_MAX_BYTES, MAX_METADATA_RESPONSE_BYTES,
    MAX_UNBOUNDED_DOWNLOAD_BYTES, MetadataVerdict, RequestHeader,
};
pub use self::verify::{
    read_bounded_bytes, verify_file_matches, verify_file_sha1, verify_file_sha256,
    verify_file_sha512,
};

#[derive(Clone)]
pub struct NetClient {
    pub(self) http: HttpClientPair,
    pub(self) gates: PoolGateManager,
    pub(self) bandwidth: GlobalBandwidthTracker,
    pub(self) inflight: Arc<DashMap<PathBuf, broadcast::Sender<SingleflightOutcome>>>,
    pub(self) mirror_pref: MirrorPreference,
    pub(self) test_stall_override: Option<(Duration, f64)>,
}

impl NetClient {
    pub fn new(
        proxy_cfg: &NetworkProxyConfig,
        mirror_pref: MirrorPreference,
        bmclapi_concurrency: usize,
    ) -> AppResult<Self> {
        Ok(Self {
            http: HttpClientPair::build(proxy_cfg)?,
            gates: PoolGateManager::new(bmclapi_concurrency),
            bandwidth: GlobalBandwidthTracker::new(),
            inflight: Arc::new(DashMap::new()),
            mirror_pref,
            test_stall_override: None,
        })
    }

    pub fn with_test_stall_threshold(mut self, window: Duration, min_bps: f64) -> Self {
        self.test_stall_override = Some((window, min_bps));
        self
    }

    pub fn with_http_pair(mut self, pair: HttpClientPair) -> Self {
        self.http = pair;
        self
    }

    pub fn mirror_preference(&self) -> MirrorPreference {
        self.mirror_pref
    }

    pub fn pool_health_snapshots(&self) -> Vec<PoolHealthSnapshot> {
        self.gates.snapshots()
    }

    pub fn raw_http(&self) -> &reqwest::Client {
        &self.http.primary
    }

    pub fn raw_no_redirect_http(&self) -> &reqwest::Client {
        &self.http.no_redirect_primary
    }

    pub(super) fn order_candidates(&self, candidates: &[CandidateUrl]) -> Vec<CandidateUrl> {
        let mut active = Vec::with_capacity(candidates.len());
        let mut cooling = Vec::new();
        for c in candidates {
            if self.gates.is_cooling_down(c.pool) {
                cooling.push(c.clone());
            } else {
                active.push(c.clone());
            }
        }
        active.extend(cooling);
        active
    }
}
