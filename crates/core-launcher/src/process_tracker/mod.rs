mod guardian;
mod launch_pipeline;
mod reconcile;
mod spawn_helpers;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use core_db::InstanceRow;
use core_types::{InstanceLockManager, ResolvedAppPaths, SafeJsUint, unix_timestamp_ms};
use dashmap::DashMap;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::sync::{Notify, broadcast};
use zeroize::Zeroizing;

use crate::args::LaunchTargetOverride;
use crate::crash_analyzer::types::CrashDiagnosisReport;
use crate::log_stream::{GameLogBatch, GameLogLine, LogLevel, LogStreamKind};

pub(super) const LOG_RING_BUFFER_CAP: usize = 100_000;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RunningInstanceInfo {
    pub instance_id: String,
    pub pid: u32,
    pub started_at_ms: SafeJsUint,
    pub reattached_from_prior_session: bool,
}

#[derive(Clone)]
pub struct GameProcessManager {
    pub(super) running: Arc<DashMap<String, ActiveProcessEntry>>,
    pub(super) log_tx: broadcast::Sender<GameLogBatch>,
    pub(super) log_ring: Arc<DashMap<String, Mutex<VecDeque<GameLogLine>>>>,
    pub(super) log_seq: Arc<DashMap<String, Arc<AtomicU64>>>,
    pub(super) crash_tx: broadcast::Sender<CrashDiagnosisReport>,
    pub(super) latest_crashes: Arc<DashMap<String, CrashDiagnosisReport>>,
    /// Retains the active or most recent session tokens per `instance_id` (wrapped in `Zeroizing`
    /// and overwritten on next launch) so post-crash `mclo.gs` uploads & diagnostic ZIP exports
    /// still receive Layer 1A exact token redaction after the game process exits.
    pub(super) active_secrets: Arc<DashMap<String, Vec<Zeroizing<String>>>>,
    /// Remembers `(account_id, target_override)` from the latest launch of each instance so
    /// H1 token refresh & crash-fix auto-relaunch preserve the exact account & quick-play target.
    pub(super) last_launch_context: Arc<DashMap<String, (String, Option<LaunchTargetOverride>)>>,
    /// Broadcasts `instance_id` on process start, exit, or reconciliation so frontend queries
    /// invalidate immediately without 3-second polling.
    pub(super) lifecycle_tx: broadcast::Sender<String>,
    pub(super) locks: InstanceLockManager,
}

pub(super) struct ActiveProcessEntry {
    pub(super) pid: u32,
    pub(super) os_start_time_sec: i64,
    pub(super) started_at_ms: u64,
    pub(super) reattached: bool,
    pub(super) paths: ResolvedAppPaths,
    pub(super) game_dir: Option<PathBuf>,
    pub(super) manual_stop: Arc<AtomicBool>,
    pub(super) exit_done: Arc<Notify>,
}

impl Default for GameProcessManager {
    fn default() -> Self {
        Self::new()
    }
}

impl GameProcessManager {
    pub fn new() -> Self {
        Self::with_locks(InstanceLockManager::new())
    }

    pub fn with_locks(locks: InstanceLockManager) -> Self {
        let (log_tx, _) = broadcast::channel(512);
        let (crash_tx, _) = broadcast::channel(64);
        let (lifecycle_tx, _) = broadcast::channel(128);
        Self {
            running: Arc::new(DashMap::new()),
            log_tx,
            log_ring: Arc::new(DashMap::new()),
            log_seq: Arc::new(DashMap::new()),
            crash_tx,
            latest_crashes: Arc::new(DashMap::new()),
            active_secrets: Arc::new(DashMap::new()),
            last_launch_context: Arc::new(DashMap::new()),
            lifecycle_tx,
            locks,
        }
    }

    pub fn subscribe_lifecycle(&self) -> broadcast::Receiver<String> {
        self.lifecycle_tx.subscribe()
    }

    pub fn last_launch_context(
        &self,
        instance_id: &str,
    ) -> Option<(String, Option<LaunchTargetOverride>)> {
        self.last_launch_context
            .get(instance_id)
            .map(|r| r.value().clone())
    }

    pub fn dismiss_crash_report(&self, instance_id: &str) {
        self.latest_crashes.remove(instance_id);
    }

    pub fn subscribe_logs(&self) -> broadcast::Receiver<GameLogBatch> {
        self.log_tx.subscribe()
    }

    pub fn subscribe_crash_reports(&self) -> broadcast::Receiver<CrashDiagnosisReport> {
        self.crash_tx.subscribe()
    }

    pub fn latest_crash_report(&self, instance_id: &str) -> Option<CrashDiagnosisReport> {
        self.latest_crashes.get(instance_id).map(|r| r.clone())
    }

    pub fn all_latest_crash_reports(&self) -> Vec<CrashDiagnosisReport> {
        self.latest_crashes
            .iter()
            .map(|r| r.value().clone())
            .collect()
    }

    pub fn record_crash_report(&self, report: CrashDiagnosisReport) {
        self.latest_crashes
            .insert(report.instance_id.clone(), report.clone());
        let _ = self.crash_tx.send(report);
    }

    pub fn active_secret_tokens(&self, instance_id: &str) -> Vec<String> {
        self.active_secrets
            .get(instance_id)
            .map(|r| r.iter().map(|z| z.as_str().to_string()).collect())
            .unwrap_or_default()
    }

    pub fn running_count(&self) -> usize {
        self.running.len()
    }

    pub fn recent_logs(&self, instance_id: &str) -> Vec<GameLogLine> {
        self.log_ring
            .get(instance_id)
            .map(|buf| buf.lock().iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn recent_logs_since(&self, instance_id: &str, after_seq_id: u64) -> Vec<GameLogLine> {
        self.log_ring
            .get(instance_id)
            .map(|buf| {
                buf.lock()
                    .iter()
                    .filter(|line| line.seq_id.get() > after_seq_id)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn clear_instance_logs(&self, instance_id: &str) {
        self.log_ring.remove(instance_id);
        self.latest_crashes.remove(instance_id);
    }

    /// Completely purges all retained in-memory state when an instance is deleted.
    pub fn purge_deleted_instance_state(&self, instance_id: &str) {
        self.log_ring.remove(instance_id);
        self.log_seq.remove(instance_id);
        self.latest_crashes.remove(instance_id);
        self.active_secrets.remove(instance_id);
        self.last_launch_context.remove(instance_id);
        let _ = self.lifecycle_tx.send(instance_id.to_string());
    }

    pub fn list_running(&self) -> Vec<RunningInstanceInfo> {
        self.running
            .iter()
            .map(|e| RunningInstanceInfo {
                instance_id: e.key().clone(),
                pid: e.value().pid,
                started_at_ms: SafeJsUint::new_saturating(e.value().started_at_ms),
                reattached_from_prior_session: e.value().reattached,
            })
            .collect()
    }

    pub fn is_running(&self, instance_id: &str) -> bool {
        self.running.contains_key(instance_id)
    }

    pub fn emit_system_line(&self, instance_id: &str, level: LogLevel, text: String) {
        let seq = self
            .log_seq
            .entry(instance_id.to_string())
            .or_insert_with(|| Arc::new(AtomicU64::new(0)))
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        self.record_and_broadcast_batch(GameLogBatch {
            instance_id: instance_id.to_string(),
            lines: vec![GameLogLine {
                seq_id: SafeJsUint::new_saturating(seq),
                timestamp_ms: SafeJsUint::new_saturating(unix_timestamp_ms()),
                stream: LogStreamKind::System,
                level,
                text,
            }],
        });
    }

    pub(super) fn record_and_broadcast_batch(&self, batch: GameLogBatch) {
        let entry = self
            .log_ring
            .entry(batch.instance_id.clone())
            .or_insert_with(|| Mutex::new(VecDeque::with_capacity(256)));
        {
            let mut ring = entry.lock();
            for line in &batch.lines {
                if ring.len() >= LOG_RING_BUFFER_CAP {
                    ring.pop_front();
                }
                ring.push_back(line.clone());
            }
        }
        let _ = self.log_tx.send(batch);
    }
}

pub fn resolve_game_dir(paths: &ResolvedAppPaths, instance: &InstanceRow) -> PathBuf {
    match instance
        .custom_game_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(custom) => PathBuf::from(custom),
        None => paths.instances_dir.join(&instance.id).join(".minecraft"),
    }
}
