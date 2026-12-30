use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Instant;

use parking_lot::{Mutex, RwLock};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::error::{AppError, AppResult};
use crate::safe_num::SafeJsUint;
use crate::task::{SubtaskSnapshot, TaskKind, TaskSnapshot, TaskStatus, unix_timestamp_ms};

struct SubtaskAtomics {
    id: u32,
    label: String,
    status: AtomicU8,
    completed_bytes: AtomicU64,
    total_bytes: AtomicU64,
}

struct EmaSpeedState {
    last_sample_at: Instant,
    last_bytes: u64,
    last_total_bytes: u64,
    ema_bps: f64,
}

/// Internal lock-free node representing a top-level task and optional thousands of subtasks.
pub struct TaskNode {
    pub task_id: String,
    pub title: String,
    pub kind: TaskKind,
    status: AtomicU8,
    message: RwLock<String>,
    error_message: RwLock<Option<String>>,
    completed_bytes: AtomicU64,
    total_bytes: AtomicU64,
    completed_units: AtomicU64,
    total_units: AtomicU64,
    active_workers: AtomicU64,
    temp_artifacts_count: AtomicU64,
    dirty_gen: AtomicU64,
    created_at_ms: u64,
    pub(super) updated_at_ms: AtomicU64,
    cancel_token: CancellationToken,
    pause_notify: Notify,
    speed_state: Mutex<EmaSpeedState>,
    subtasks: RwLock<Vec<Arc<SubtaskAtomics>>>,
}

impl TaskNode {
    pub(super) fn new(
        task_id: String,
        title: String,
        kind: TaskKind,
        total_units: u32,
        total_bytes: u64,
    ) -> Self {
        let now_ms = unix_timestamp_ms();
        Self {
            task_id,
            title,
            kind,
            status: AtomicU8::new(TaskStatus::Running as u8),
            message: RwLock::new("正在初始化任务...".to_string()),
            error_message: RwLock::new(None),
            completed_bytes: AtomicU64::new(0),
            total_bytes: AtomicU64::new(total_bytes),
            completed_units: AtomicU64::new(0),
            total_units: AtomicU64::new(u64::from(total_units)),
            active_workers: AtomicU64::new(0),
            temp_artifacts_count: AtomicU64::new(0),
            dirty_gen: AtomicU64::new(1),
            created_at_ms: now_ms,
            updated_at_ms: AtomicU64::new(now_ms),
            cancel_token: CancellationToken::new(),
            pause_notify: Notify::new(),
            speed_state: Mutex::new(EmaSpeedState {
                last_sample_at: Instant::now(),
                last_bytes: 0,
                last_total_bytes: total_bytes,
                ema_bps: 0.0,
            }),
            subtasks: RwLock::new(Vec::new()),
        }
    }

    #[inline]
    pub fn mark_dirty(&self) {
        self.updated_at_ms
            .store(unix_timestamp_ms(), Ordering::Relaxed);
        self.dirty_gen.fetch_add(1, Ordering::Release);
    }

    #[inline]
    pub fn dirty_gen(&self) -> u64 {
        self.dirty_gen.load(Ordering::Acquire)
    }

    #[inline]
    pub fn status(&self) -> TaskStatus {
        TaskStatus::from_u8(self.status.load(Ordering::Acquire))
    }

    #[inline]
    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel_token.clone()
    }

    pub fn set_message(&self, msg: impl Into<String>) {
        *self.message.write() = msg.into();
        self.mark_dirty();
    }

    pub fn preallocate_subtasks(&self, items: Vec<(u32, String, u64)>) {
        let mut subtask_total_bytes = 0u64;
        let mut list = Vec::with_capacity(items.len());
        for (id, label, size) in items {
            subtask_total_bytes = subtask_total_bytes.saturating_add(size);
            list.push(Arc::new(SubtaskAtomics {
                id,
                label,
                status: AtomicU8::new(TaskStatus::Paused as u8),
                completed_bytes: AtomicU64::new(0),
                total_bytes: AtomicU64::new(size),
            }));
        }
        let prior_completed = self.completed_bytes.load(Ordering::Relaxed);
        let prior_units = self.completed_units.load(Ordering::Relaxed);
        self.total_units.fetch_max(
            prior_units.saturating_add(list.len() as u64),
            Ordering::Relaxed,
        );
        self.total_bytes.fetch_max(
            prior_completed.saturating_add(subtask_total_bytes),
            Ordering::Relaxed,
        );
        *self.subtasks.write() = list;
        self.mark_dirty();
    }

    #[inline]
    pub fn add_bytes(&self, delta: u64) {
        if delta > 0 {
            self.completed_bytes.fetch_add(delta, Ordering::Relaxed);
            self.mark_dirty();
        }
    }

    /// Rolls back previously reported in-flight bytes when a failed mirror attempt restarts cleanly.
    #[inline]
    pub fn rollback_bytes(&self, delta: u64) {
        if delta == 0 {
            return;
        }
        let _ = self
            .completed_bytes
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                Some(v.saturating_sub(delta))
            });
        let current = self.completed_bytes.load(Ordering::Relaxed);
        self.speed_state.lock().last_bytes = current;
        self.mark_dirty();
    }

    #[inline]
    pub fn add_total_bytes(&self, delta: u64) {
        if delta > 0 {
            self.total_bytes.fetch_add(delta, Ordering::Relaxed);
            self.mark_dirty();
        }
    }

    #[inline]
    pub fn add_total_units(&self, delta: u64) {
        if delta > 0 {
            self.total_units.fetch_add(delta, Ordering::Relaxed);
            self.mark_dirty();
        }
    }

    #[inline]
    pub fn add_subtask_bytes(&self, subtask_index: usize, delta: u64) {
        if delta == 0 {
            return;
        }
        if let Some(sub) = self.subtasks.read().get(subtask_index) {
            sub.completed_bytes.fetch_add(delta, Ordering::Relaxed);
        }
        self.completed_bytes.fetch_add(delta, Ordering::Relaxed);
        self.mark_dirty();
    }

    #[inline]
    pub fn rollback_subtask_bytes(&self, subtask_index: usize, delta: u64) {
        if delta == 0 {
            return;
        }
        if let Some(sub) = self.subtasks.read().get(subtask_index) {
            let _ = sub
                .completed_bytes
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                    Some(v.saturating_sub(delta))
                });
        }
        self.rollback_bytes(delta);
    }

    pub fn set_subtask_status(&self, subtask_index: usize, status: TaskStatus) {
        if let Some(sub) = self.subtasks.read().get(subtask_index) {
            sub.status.store(status as u8, Ordering::Release);
            self.mark_dirty();
        }
    }

    #[inline]
    pub fn inc_active_workers(&self) {
        self.active_workers.fetch_add(1, Ordering::Relaxed);
        self.mark_dirty();
    }

    #[inline]
    pub fn dec_active_workers(&self) {
        let _ = self
            .active_workers
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                Some(v.saturating_sub(1))
            });
        self.mark_dirty();
    }

    #[inline]
    pub fn inc_temp_artifacts(&self) {
        self.temp_artifacts_count.fetch_add(1, Ordering::Relaxed);
        self.mark_dirty();
    }

    #[inline]
    pub fn dec_temp_artifacts(&self) {
        let _ = self
            .temp_artifacts_count
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                Some(v.saturating_sub(1))
            });
        self.mark_dirty();
    }

    #[inline]
    pub fn inc_completed_units(&self) {
        self.completed_units.fetch_add(1, Ordering::Relaxed);
        self.mark_dirty();
    }

    pub fn pause(&self) -> bool {
        let swapped = self
            .status
            .compare_exchange(
                TaskStatus::Running as u8,
                TaskStatus::Paused as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok();
        if swapped {
            self.set_message("任务已暂停，点击继续可无缝恢复");
        }
        swapped
    }

    pub fn resume(&self) -> bool {
        let swapped = self
            .status
            .compare_exchange(
                TaskStatus::Paused as u8,
                TaskStatus::Running as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok();
        if swapped {
            self.speed_state.lock().last_sample_at = Instant::now();
            self.set_message("正在并发执行任务...");
            self.pause_notify.notify_waiters();
        }
        swapped
    }

    pub fn request_cancel(&self) -> bool {
        let swapped = self
            .status
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |raw| {
                let cur = TaskStatus::from_u8(raw);
                if cur.is_terminal() || cur == TaskStatus::Canceling {
                    None
                } else {
                    Some(TaskStatus::Canceling as u8)
                }
            })
            .is_ok();
        if !swapped {
            return false;
        }
        self.cancel_token.cancel();
        self.pause_notify.notify_waiters();
        self.set_message("正在取消并清理临时分片文件...");
        true
    }

    pub fn is_canceled(&self) -> bool {
        self.cancel_token.is_cancelled()
    }

    pub async fn checkpoint(&self) -> AppResult<()> {
        loop {
            let notified = self.pause_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            if self.cancel_token.is_cancelled() {
                return Err(AppError::Canceled);
            }
            if self.status() != TaskStatus::Paused {
                return Ok(());
            }
            tokio::select! {
                biased;
                () = self.cancel_token.cancelled() => return Err(AppError::Canceled),
                () = notified => {}
            }
        }
    }

    pub fn mark_completed(&self, summary: impl Into<String>) {
        let transitioned = self
            .status
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |raw| {
                if TaskStatus::from_u8(raw).is_terminal() {
                    None
                } else {
                    Some(TaskStatus::Completed as u8)
                }
            })
            .is_ok();
        if !transitioned {
            return;
        }
        let total_units = self.total_units.load(Ordering::Relaxed);
        if total_units > 0 {
            self.completed_units.store(total_units, Ordering::Relaxed);
        }
        self.active_workers.store(0, Ordering::Relaxed);
        self.temp_artifacts_count.store(0, Ordering::Relaxed);
        *self.message.write() = summary.into();
        for sub in self.subtasks.read().iter() {
            let st = TaskStatus::from_u8(sub.status.load(Ordering::Acquire));
            if !st.is_terminal() {
                sub.status
                    .store(TaskStatus::Completed as u8, Ordering::Release);
            }
        }
        self.mark_dirty();
    }

    pub fn mark_canceled(&self, summary: impl Into<String>) {
        let transitioned = self
            .status
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |raw| {
                if TaskStatus::from_u8(raw).is_terminal() {
                    None
                } else {
                    Some(TaskStatus::Canceled as u8)
                }
            })
            .is_ok();
        if !transitioned {
            return;
        }
        self.active_workers.store(0, Ordering::Relaxed);
        self.temp_artifacts_count.store(0, Ordering::Relaxed);
        *self.message.write() = summary.into();
        for sub in self.subtasks.read().iter() {
            let st = TaskStatus::from_u8(sub.status.load(Ordering::Acquire));
            if !st.is_terminal() {
                sub.status
                    .store(TaskStatus::Canceled as u8, Ordering::Release);
            }
        }
        self.mark_dirty();
    }

    pub fn mark_failed(&self, err: impl Into<String>) {
        let transitioned = self
            .status
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |raw| {
                if TaskStatus::from_u8(raw).is_terminal() {
                    None
                } else {
                    Some(TaskStatus::Failed as u8)
                }
            })
            .is_ok();
        if !transitioned {
            return;
        }
        let err_str = err.into();
        self.active_workers.store(0, Ordering::Relaxed);
        *self.error_message.write() = Some(err_str.clone());
        *self.message.write() = format!("任务失败：{err_str}");
        for sub in self.subtasks.read().iter() {
            let st = TaskStatus::from_u8(sub.status.load(Ordering::Acquire));
            if !st.is_terminal() {
                sub.status
                    .store(TaskStatus::Failed as u8, Ordering::Release);
            }
        }
        self.mark_dirty();
    }

    /// Checks whether a running task with non-zero cached EMA speed has stalled for `>= 750ms`
    /// with zero byte progress, decaying speed down to `0 B/s` so the UI never freezes on stale speed.
    /// Returns `true` only when `ema_bps` meaningfully decayed (preserving zero idle wakeups once `0`).
    pub(super) fn check_stall_speed_decay(&self) -> bool {
        if self.status() != TaskStatus::Running {
            return false;
        }
        let completed = self.completed_bytes.load(Ordering::Relaxed);
        let mut st = self.speed_state.lock();
        if st.ema_bps < 1.0 {
            return false;
        }
        let now = Instant::now();
        let dt = now.duration_since(st.last_sample_at).as_secs_f64();
        if dt < 0.75 || completed != st.last_bytes {
            return false;
        }
        let next_ema = st.ema_bps * 0.4;
        st.ema_bps = if next_ema < 64.0 { 0.0 } else { next_ema };
        st.last_sample_at = now;
        drop(st);
        self.mark_dirty();
        true
    }

    pub fn snapshot(&self, include_subtasks: bool) -> TaskSnapshot {
        let status = self.status();
        let completed_bytes = self.completed_bytes.load(Ordering::Relaxed);
        let raw_total_bytes = self.total_bytes.load(Ordering::Relaxed);
        let total_bytes = if raw_total_bytes > 0 {
            raw_total_bytes.max(completed_bytes)
        } else {
            0
        };
        let total_units = self.total_units.load(Ordering::Relaxed) as u32;
        let raw_completed_units = self.completed_units.load(Ordering::Relaxed) as u32;
        let completed_units = if total_units > 0 {
            raw_completed_units.min(total_units)
        } else {
            raw_completed_units
        };
        let active_workers = self.active_workers.load(Ordering::Relaxed) as u32;
        let temp_artifacts_count = self.temp_artifacts_count.load(Ordering::Relaxed) as u32;

        let (speed_bps, eta_seconds) = {
            let mut st = self.speed_state.lock();
            if status != TaskStatus::Running {
                st.ema_bps = 0.0;
                st.last_bytes = completed_bytes;
                st.last_sample_at = Instant::now();
                (0u64, None)
            } else {
                let now = Instant::now();
                let dt = now.duration_since(st.last_sample_at).as_secs_f64();
                if total_bytes != st.last_total_bytes {
                    st.last_total_bytes = total_bytes;
                    st.last_sample_at = now;
                    st.last_bytes = completed_bytes;
                } else if dt >= 0.04 {
                    let delta = completed_bytes.saturating_sub(st.last_bytes) as f64;
                    let instant_bps = delta / dt;
                    st.ema_bps = if st.ema_bps <= 1.0 {
                        instant_bps
                    } else {
                        let blended = st.ema_bps * 0.75 + instant_bps * 0.25;
                        if delta == 0.0 && blended < 64.0 {
                            0.0
                        } else {
                            blended
                        }
                    };
                    st.last_bytes = completed_bytes;
                    st.last_sample_at = now;
                }
                let bps = st.ema_bps.max(0.0) as u64;
                let eta = if bps > 0 && total_bytes > completed_bytes {
                    Some(((total_bytes - completed_bytes) / bps).min(u64::from(u32::MAX)) as u32)
                } else {
                    None
                };
                (bps, eta)
            }
        };

        let subtasks = if include_subtasks {
            self.subtasks
                .read()
                .iter()
                .map(|sub| SubtaskSnapshot {
                    id: sub.id,
                    label: sub.label.clone(),
                    status: TaskStatus::from_u8(sub.status.load(Ordering::Acquire)),
                    completed_bytes: SafeJsUint::new_saturating(
                        sub.completed_bytes.load(Ordering::Relaxed),
                    ),
                    total_bytes: SafeJsUint::new_saturating(
                        sub.total_bytes.load(Ordering::Relaxed),
                    ),
                })
                .collect()
        } else {
            Vec::new()
        };

        TaskSnapshot {
            task_id: self.task_id.clone(),
            title: self.title.clone(),
            kind: self.kind,
            status,
            message: self.message.read().clone(),
            completed_bytes: SafeJsUint::new_saturating(completed_bytes),
            total_bytes: SafeJsUint::new_saturating(total_bytes),
            completed_units,
            total_units,
            active_workers,
            temp_artifacts_count,
            speed_bytes_per_sec: SafeJsUint::new_saturating(speed_bps),
            eta_seconds,
            created_at_ms: SafeJsUint::new_saturating(self.created_at_ms),
            updated_at_ms: SafeJsUint::new_saturating(self.updated_at_ms.load(Ordering::Relaxed)),
            error_message: self.error_message.read().clone(),
            subtasks,
        }
    }
}
