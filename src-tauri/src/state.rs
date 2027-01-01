use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use core_auth::{AccountClaimRegistry, CredentialVault};
use core_db::Database;
use core_launcher::GameProcessManager;
use core_modplatform::{BlockedDownloadRegistry, IconBackfillReport};
use core_net::NetClient;
use core_p2p::P2pRoomManager;
use core_types::{
    AppSecrets, BootstrapConfig, EnvironmentSafetyReport, InstanceLockManager, ResolvedAppPaths,
    TaskRegistry, UiErrorPayload,
};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio_util::sync::CancellationToken;
use tracing_appender::non_blocking::WorkerGuard;

use crate::prewarm_coordinator::PrewarmCoordinatorState;
use crate::single_instance::SingleInstanceGuard;
use crate::visual_assets::VisualAssetCache;

pub type IconBackfillWatchResult = Result<IconBackfillReport, Box<UiErrorPayload>>;
pub type IconBackfillInflightSlot = (
    bool,
    tokio::sync::watch::Receiver<Option<IconBackfillWatchResult>>,
);

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PendingCliActionDto {
    pub kind: String, // "show_instance" | "import_modpack" | "launch_error"
    pub value: String,
}

pub type StreamSubscriptionSlot = Mutex<Option<(String, CancellationToken)>>;

/// Replaces the active stream subscription token with `subscription_id`, cancelling any
/// previous sampler immediately so only one active stream runs per slot.
pub fn replace_stream_subscription(
    slot: &StreamSubscriptionSlot,
    subscription_id: String,
) -> CancellationToken {
    let next_token = CancellationToken::new();
    let mut guard = slot.lock();
    if let Some((_, prev_token)) = guard.replace((subscription_id, next_token.clone())) {
        prev_token.cancel();
    }
    next_token
}

/// Cancels and clears the active stream subscription ONLY if `subscription_id` matches the
/// currently active slot owner, preventing late cleanup of an unmounted component from killing
/// a newly mounted subscriber.
pub fn cancel_stream_subscription_if_matches(
    slot: &StreamSubscriptionSlot,
    subscription_id: &str,
) -> bool {
    let mut guard = slot.lock();
    if guard
        .as_ref()
        .is_some_and(|(active_id, _)| active_id == subscription_id)
    {
        if let Some((_, tok)) = guard.take() {
            tok.cancel();
        }
        return true;
    }
    false
}

pub struct AppState {
    pub paths: ResolvedAppPaths,
    pub bootstrap_config: RwLock<BootstrapConfig>,
    pub safety_report: EnvironmentSafetyReport,
    pub db: Database,
    pub net: NetClient,
    pub vault: CredentialVault,
    pub claims: AccountClaimRegistry,
    pub processes: GameProcessManager,
    pub p2p: Arc<P2pRoomManager>,
    pub blocked_downloads: BlockedDownloadRegistry,
    pub visuals: VisualAssetCache,
    pub tasks: TaskRegistry,
    pub instance_locks: InstanceLockManager,
    pub secrets: RwLock<AppSecrets>,
    pub ms_login_seq: AtomicU64,
    pub ms_login_cancel: Mutex<Option<(u64, CancellationToken)>>,
    pub task_bus_sampler_token: StreamSubscriptionSlot,
    pub log_sampler_token: StreamSubscriptionSlot,
    pub crash_sampler_token: StreamSubscriptionSlot,
    pub p2p_sampler_token: StreamSubscriptionSlot,
    pub pending_cli_action: Mutex<Option<PendingCliActionDto>>,
    pub icon_backfill_inflight: Mutex<HashMap<String, IconBackfillInflightSlot>>,
    pub icon_backfill_cooldown_ms: Mutex<HashMap<String, u64>>,
    pub prewarm: PrewarmCoordinatorState,
    pub single_instance_fingerprint: String,
    pub single_instance_guard: SingleInstanceGuard,
    pub log_guard: Mutex<Option<WorkerGuard>>,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        paths: ResolvedAppPaths,
        safety_report: EnvironmentSafetyReport,
        db: Database,
        net: NetClient,
        vault: CredentialVault,
        claims: AccountClaimRegistry,
        processes: GameProcessManager,
        tasks: TaskRegistry,
        instance_locks: InstanceLockManager,
        secrets: AppSecrets,
        single_instance_guard: SingleInstanceGuard,
        log_guard: WorkerGuard,
    ) -> Arc<Self> {
        let fingerprint = single_instance_guard.lock_fingerprint.clone();
        let initial_bootstrap = paths.bootstrap_config.clone();
        let p2p = Arc::new(P2pRoomManager::new(paths.clone()));
        Arc::new(Self {
            paths,
            bootstrap_config: RwLock::new(initial_bootstrap),
            safety_report,
            db,
            net,
            vault,
            claims,
            processes,
            p2p,
            blocked_downloads: BlockedDownloadRegistry::new(),
            visuals: VisualAssetCache::new(),
            tasks,
            instance_locks,
            secrets: RwLock::new(secrets),
            ms_login_seq: AtomicU64::new(0),
            ms_login_cancel: Mutex::new(None),
            task_bus_sampler_token: Mutex::new(None),
            log_sampler_token: Mutex::new(None),
            crash_sampler_token: Mutex::new(None),
            p2p_sampler_token: Mutex::new(None),
            pending_cli_action: Mutex::new(None),
            icon_backfill_inflight: Mutex::new(HashMap::new()),
            icon_backfill_cooldown_ms: Mutex::new(HashMap::new()),
            prewarm: PrewarmCoordinatorState::new(),
            single_instance_fingerprint: fingerprint,
            single_instance_guard,
            log_guard: Mutex::new(Some(log_guard)),
        })
    }

    pub fn begin_ms_login_attempt(&self) -> (u64, CancellationToken) {
        let seq = self.ms_login_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let token = CancellationToken::new();
        let mut guard = self.ms_login_cancel.lock();
        if let Some((_, prev)) = guard.replace((seq, token.clone())) {
            prev.cancel();
        }
        (seq, token)
    }

    pub fn finish_ms_login_attempt(&self, seq: u64) {
        let mut guard = self.ms_login_cancel.lock();
        if guard
            .as_ref()
            .is_some_and(|(active_seq, _)| *active_seq == seq)
        {
            *guard = None;
        }
    }

    pub fn cancel_active_ms_login(&self) -> bool {
        if let Some((_, tok)) = self.ms_login_cancel.lock().take() {
            tok.cancel();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_of_order_unsubscribe_never_cancels_newer_subscription() {
        let slot: StreamSubscriptionSlot = Mutex::new(None);
        let tok_a = replace_stream_subscription(&slot, "sub-a".to_string());
        assert!(!tok_a.is_cancelled());

        let tok_b = replace_stream_subscription(&slot, "sub-b".to_string());
        assert!(
            tok_a.is_cancelled(),
            "replacing subscription must cancel older sampler"
        );
        assert!(!tok_b.is_cancelled());

        // Stale cleanup from unmounted `sub-a` arrives AFTER `sub-b` subscribed:
        assert!(!cancel_stream_subscription_if_matches(&slot, "sub-a"));
        assert!(
            !tok_b.is_cancelled(),
            "stale unsubscribe(sub-a) must NEVER cancel active sub-b"
        );

        assert!(cancel_stream_subscription_if_matches(&slot, "sub-b"));
        assert!(tok_b.is_cancelled());
    }
}
