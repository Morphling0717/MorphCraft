use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_db::Database;
use core_types::{AppError, AppResult, ResolvedAppPaths};
use dashmap::DashMap;
use parking_lot::{Mutex, RwLock};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::models::BlockedDownloadSessionDto;

use super::session_mutator::{BlockedSessionInner, TrackedBlockedEntry};
use super::{BlockedCaptureCallback, BlockedFileSpec, BlockedSessionChangeHook};

pub(super) const COMPLETED_SESSION_RETENTION: Duration = Duration::from_secs(10 * 60);

/// Global registry of active blocked download watcher sessions.
#[derive(Clone, Default)]
pub struct BlockedDownloadRegistry {
    sessions: Arc<DashMap<String, Arc<BlockedSessionInner>>>,
    on_change: Arc<RwLock<Option<BlockedSessionChangeHook>>>,
}

impl BlockedDownloadRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_on_change_hook(&self, hook: BlockedSessionChangeHook) {
        *self.on_change.write() = Some(hook);
    }

    fn prune_stale_sessions(&self) {
        let now = Instant::now();
        let to_remove: Vec<String> = self
            .sessions
            .iter()
            .filter_map(|entry| {
                let inner = entry.value();
                let expired = inner.finished_at.lock().is_some_and(|t| {
                    now.saturating_duration_since(t) >= COMPLETED_SESSION_RETENTION
                });
                expired.then(|| entry.key().clone())
            })
            .collect();
        for sid in to_remove {
            self.sessions.remove(&sid);
        }
    }

    pub fn start_session(
        &self,
        db: Database,
        paths: ResolvedAppPaths,
        instance_id: Option<String>,
        specs: Vec<BlockedFileSpec>,
        extra_watch_dirs: Vec<PathBuf>,
        on_capture: Option<BlockedCaptureCallback>,
    ) -> BlockedDownloadSessionDto {
        self.prune_stale_sessions();

        let session_id = Uuid::now_v7().to_string();
        let mut watched_dirs = Vec::new();
        if let Some(dl_dir) = directories::UserDirs::new()
            .and_then(|u| u.download_dir().map(PathBuf::from))
            .filter(|p| p.is_dir())
        {
            watched_dirs.push(dl_dir);
        }
        for d in extra_watch_dirs {
            if d.is_dir() && !watched_dirs.contains(&d) {
                watched_dirs.push(d);
            }
        }

        let entries: Vec<TrackedBlockedEntry> = specs
            .into_iter()
            .map(|spec| TrackedBlockedEntry {
                spec,
                in_flight: false,
                consecutive_cb_errors: 0,
                captured_blob: None,
                captured_path: None,
                status_message: "等待从浏览器下载或直接拖入文件...".to_string(),
            })
            .collect();

        let inner = Arc::new(BlockedSessionInner {
            session_id: session_id.clone(),
            instance_id,
            watched_dirs,
            started_at: Instant::now(),
            finished_at: Mutex::new(None),
            entries: Mutex::new(entries),
            retry_states: Mutex::new(HashMap::new()),
            verified_paths: Mutex::new(HashMap::new()),
            cancel: CancellationToken::new(),
            notify: Notify::new(),
            db,
            paths,
            on_capture,
            on_change: self.on_change.clone(),
        });

        let dto = inner.snapshot_dto();
        self.sessions.insert(session_id, inner.clone());
        inner.emit_change_with_dto(&dto);
        let weak_sessions = Arc::downgrade(&self.sessions);

        tokio::spawn(async move {
            inner.run_watch_loop(weak_sessions).await;
        });

        dto
    }

    pub fn get_session_state(&self, session_id: &str) -> Option<BlockedDownloadSessionDto> {
        self.prune_stale_sessions();
        self.sessions.get(session_id).map(|s| s.snapshot_dto())
    }

    pub async fn submit_paths(
        &self,
        session_id: &str,
        paths: Vec<String>,
    ) -> AppResult<BlockedDownloadSessionDto> {
        let inner = self
            .sessions
            .get(session_id)
            .map(|r| r.value().clone())
            .ok_or_else(|| AppError::Validation("该受限文件捕获会话已结束或不存在".to_string()))?;

        if inner.cancel.is_cancelled() {
            return Err(AppError::Validation(
                "该受限文件捕获会话已被取消".to_string(),
            ));
        }

        let path_bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        let had_paths = !path_bufs.is_empty();
        let mut matched_any = false;
        for p in path_bufs {
            if inner.inspect_candidate_path(&p, true).await {
                matched_any = true;
            }
        }
        let snap = inner.snapshot_dto();
        if had_paths && !matched_any && !snap.all_captured {
            return Err(AppError::Validation(
                "拖入的文件与待捕获受限模组的哈希或体积均不匹配，请确认已在官网下载对应版本。"
                    .to_string(),
            ));
        }
        Ok(snap)
    }

    pub fn cancel_session(&self, session_id: &str) -> Option<BlockedDownloadSessionDto> {
        let inner = self.sessions.get(session_id).map(|r| r.value().clone())?;
        inner.cancel.cancel();
        *inner.finished_at.lock() = Some(Instant::now());
        inner.notify.notify_waiters();
        let dto = inner.snapshot_dto();
        inner.emit_change_with_dto(&dto);
        self.sessions.remove(session_id);
        Some(dto)
    }

    pub fn cancel_sessions_for_instance(&self, instance_id: &str) {
        let matching_ids: Vec<String> = self
            .sessions
            .iter()
            .filter_map(|r| {
                r.value()
                    .instance_id
                    .as_deref()
                    .filter(|id| *id == instance_id)
                    .map(|_| r.key().clone())
            })
            .collect();
        for sid in matching_ids {
            let _ = self.cancel_session(&sid);
        }
    }

    pub fn has_pending_session_for_instance(&self, instance_id: &str) -> bool {
        self.sessions.iter().any(|r| {
            let inner = r.value();
            inner.instance_id.as_deref() == Some(instance_id)
                && !inner.cancel.is_cancelled()
                && !inner.all_done()
        })
    }

    pub async fn wait_until_finished(
        &self,
        session_id: &str,
        timeout: Duration,
    ) -> Option<BlockedDownloadSessionDto> {
        let inner = self.sessions.get(session_id).map(|r| r.value().clone())?;
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let snap = inner.snapshot_dto();
            if snap.all_captured || snap.canceled {
                return Some(snap);
            }
            if tokio::time::Instant::now() >= deadline {
                return Some(snap);
            }
            let _ = tokio::time::timeout(Duration::from_millis(200), inner.notify.notified()).await;
        }
    }
}
