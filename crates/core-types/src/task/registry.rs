use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dashmap::DashMap;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::safe_num::SafeJsUint;
use crate::task::{TaskBusFrame, TaskKind, TaskNode, TaskSnapshot, unix_timestamp_ms};

/// Global task registry backing the 20Hz `TaskBus` sampler.
#[derive(Clone)]
pub struct TaskRegistry {
    tasks: Arc<DashMap<String, Arc<TaskNode>>>,
    seq: Arc<AtomicU64>,
}

impl Default for TaskRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskRegistry {
    pub fn new() -> Self {
        Self {
            tasks: Arc::new(DashMap::new()),
            seq: Arc::new(AtomicU64::new(0)),
        }
    }

    #[inline]
    pub fn next_seq(&self) -> SafeJsUint {
        SafeJsUint::new_saturating(self.seq.fetch_add(1, Ordering::AcqRel) + 1)
    }

    pub fn create_task(
        &self,
        title: impl Into<String>,
        kind: TaskKind,
        total_units: u32,
        total_bytes: u64,
    ) -> Arc<TaskNode> {
        self.prune_old_terminal_tasks();
        let task_id = Uuid::now_v7().to_string();
        let node = Arc::new(TaskNode::new(
            task_id.clone(),
            title.into(),
            kind,
            total_units,
            total_bytes,
        ));
        self.tasks.insert(task_id, node.clone());
        node
    }

    /// Prevents unbounded memory growth in long-running launcher sessions by pruning excess
    /// finished tasks (retaining all active tasks and up to 200 most recent terminal tasks).
    pub fn prune_old_terminal_tasks(&self) {
        const MAX_TERMINAL_TASKS: usize = 200;
        const STALE_SOFT_LIMIT: usize = 64;
        const STALE_AGE_MS: u64 = 10 * 60 * 1000;

        let now_ms = unix_timestamp_ms();
        let mut terminal: Vec<(String, u64)> = self
            .tasks
            .iter()
            .filter_map(|entry| {
                let node = entry.value();
                if node.status().is_terminal() {
                    Some((
                        node.task_id.clone(),
                        node.updated_at_ms.load(Ordering::Relaxed),
                    ))
                } else {
                    None
                }
            })
            .collect();

        if terminal.len() <= STALE_SOFT_LIMIT {
            return;
        }
        terminal.sort_by_key(|(_, ts)| std::cmp::Reverse(*ts));
        for (idx, (id, updated_at)) in terminal.into_iter().enumerate() {
            if idx >= MAX_TERMINAL_TASKS
                || (idx >= STALE_SOFT_LIMIT && now_ms.saturating_sub(updated_at) >= STALE_AGE_MS)
            {
                self.tasks.remove(&id);
            }
        }
    }

    pub fn get(&self, task_id: &str) -> Option<Arc<TaskNode>> {
        self.tasks.get(task_id).map(|entry| entry.value().clone())
    }

    /// Returns the number of currently active (non-terminal) tasks in `O(N)` lock-free shards.
    pub fn active_running_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|entry| !entry.value().status().is_terminal())
            .count()
    }

    /// Fast boolean check for whether any background task is currently running/paused/canceling.
    pub fn has_active_tasks(&self) -> bool {
        self.tasks
            .iter()
            .any(|entry| !entry.value().status().is_terminal())
    }

    pub fn pause(&self, task_id: &str) -> AppResult<bool> {
        let node = self.get(task_id).ok_or_else(|| AppError::TaskNotFound {
            task_id: task_id.to_string(),
        })?;
        Ok(node.pause())
    }

    pub fn resume(&self, task_id: &str) -> AppResult<bool> {
        let node = self.get(task_id).ok_or_else(|| AppError::TaskNotFound {
            task_id: task_id.to_string(),
        })?;
        Ok(node.resume())
    }

    pub fn cancel(&self, task_id: &str) -> AppResult<bool> {
        let node = self.get(task_id).ok_or_else(|| AppError::TaskNotFound {
            task_id: task_id.to_string(),
        })?;
        Ok(node.request_cancel())
    }

    pub fn dismiss(&self, task_id: &str) -> AppResult<bool> {
        let Some(node) = self.get(task_id) else {
            return Ok(false);
        };
        if !node.status().is_terminal() {
            return Ok(false);
        }
        self.tasks.remove(task_id);
        Ok(true)
    }

    /// Produces a `FullSync` frame and resets `last_seen_gens` for the caller sampler.
    pub fn full_sync_frame(
        &self,
        include_subtasks: bool,
        last_seen_gens: &mut HashMap<String, u64>,
    ) -> TaskBusFrame {
        last_seen_gens.clear();
        let mut snapshots: Vec<TaskSnapshot> = self
            .tasks
            .iter()
            .map(|entry| {
                let node = entry.value();
                last_seen_gens.insert(node.task_id.clone(), node.dirty_gen());
                node.snapshot(include_subtasks)
            })
            .collect();
        snapshots.sort_by_key(|s| std::cmp::Reverse(s.created_at_ms.get()));
        TaskBusFrame::FullSync {
            seq: self.next_seq(),
            emitted_at_ms: SafeJsUint::new_saturating(unix_timestamp_ms()),
            tasks: snapshots,
        }
    }

    /// Samples only tasks whose `dirty_gen` advanced since the previous tick (plus decaying
    /// stalled active downloads down to `0 B/s` so UI speed indicators never freeze).
    /// Returns `None` when nothing changed (zero idle IPC wakeups).
    pub fn sample_delta_frame(
        &self,
        include_subtasks: bool,
        last_seen_gens: &mut HashMap<String, u64>,
    ) -> Option<TaskBusFrame> {
        let mut updated = Vec::new();
        for entry in self.tasks.iter() {
            let node = entry.value();
            let _ = node.check_stall_speed_decay();
            let current_gen = node.dirty_gen();
            let prev = last_seen_gens.get(&node.task_id).copied();
            if prev != Some(current_gen) {
                last_seen_gens.insert(node.task_id.clone(), current_gen);
                updated.push(node.snapshot(include_subtasks));
            }
        }

        let removed_ids: Vec<String> = last_seen_gens
            .keys()
            .filter(|id| !self.tasks.contains_key(id.as_str()))
            .cloned()
            .collect();
        for id in &removed_ids {
            last_seen_gens.remove(id);
        }

        if updated.is_empty() && removed_ids.is_empty() {
            return None;
        }

        Some(TaskBusFrame::DeltaBatch {
            seq: self.next_seq(),
            emitted_at_ms: SafeJsUint::new_saturating(unix_timestamp_ms()),
            updated,
            removed_ids,
        })
    }
}
