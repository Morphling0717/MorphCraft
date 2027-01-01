use std::future::Future;
use std::sync::Arc;

use dashmap::DashMap;
use parking_lot::Mutex;
use uuid::Uuid;

use crate::error::{AppError, AppResult};

tokio::task_local! {
    /// Identifies the active long-running owner token for the current async task tree.
    /// Allows nested helper calls inside an instance install/update worker to re-enter
    /// the same locked instance without deadlocking, while rejecting concurrent external mutations.
    static ACTIVE_LOCK_OWNER: Uuid;
}

#[derive(Debug, Clone)]
struct LockEntry {
    owner_token: Uuid,
    reason: String,
    depth: usize,
}

/// Domain-sharded per-instance async lock manager with task-local re-entrancy exemption.
#[derive(Debug, Default, Clone)]
pub struct InstanceLockManager {
    locks: Arc<DashMap<String, Arc<Mutex<Option<LockEntry>>>>>,
}

/// RAII lease releasing an acquired instance lock (or decrementing re-entrant depth) on drop.
pub struct InstanceLockGuard {
    slot: Arc<Mutex<Option<LockEntry>>>,
    owner_token: Uuid,
}

impl Drop for InstanceLockGuard {
    fn drop(&mut self) {
        let mut guard = self.slot.lock();
        if let Some(entry) = guard.as_mut()
            && entry.owner_token == self.owner_token
        {
            if entry.depth <= 1 {
                *guard = None;
            } else {
                entry.depth -= 1;
            }
        }
    }
}

impl InstanceLockManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `fut` inside a new task-local owner scope so nested calls on the same worker
    /// share the same `owner_token`.
    pub async fn scope_owner<F, R>(&self, owner_token: Uuid, fut: F) -> R
    where
        F: Future<Output = R>,
    {
        ACTIVE_LOCK_OWNER.scope(owner_token, fut).await
    }

    /// Returns the active task-local owner token if inside `scope_owner`.
    pub fn current_owner() -> Option<Uuid> {
        ACTIVE_LOCK_OWNER.try_with(|id| *id).ok()
    }

    /// Attempts to acquire an exclusive lock on `instance_id` without blocking.
    ///
    /// - If unlocked: acquires the lock under the current task-local owner (or a fresh ephemeral UUID).
    /// - If already locked by the *same* task-local owner: increments re-entrant depth and succeeds.
    /// - If locked by a *different* task: immediately returns `AppError::InstanceBusy`.
    pub fn try_acquire(
        &self,
        instance_id: &str,
        reason: impl Into<String>,
    ) -> AppResult<InstanceLockGuard> {
        let caller_token = Self::current_owner().unwrap_or_else(Uuid::now_v7);
        let slot = self
            .locks
            .entry(instance_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(None)))
            .clone();

        let mut guard = slot.lock();
        match guard.as_mut() {
            None => {
                *guard = Some(LockEntry {
                    owner_token: caller_token,
                    reason: reason.into(),
                    depth: 1,
                });
                Ok(InstanceLockGuard {
                    slot: slot.clone(),
                    owner_token: caller_token,
                })
            }
            Some(entry) if entry.owner_token == caller_token => {
                entry.depth += 1;
                Ok(InstanceLockGuard {
                    slot: slot.clone(),
                    owner_token: caller_token,
                })
            }
            Some(entry) => Err(AppError::InstanceBusy {
                instance_id: instance_id.to_string(),
                reason: entry.reason.clone(),
            }),
        }
    }

    /// Checks whether `instance_id` is currently locked by any task.
    pub fn lock_reason(&self, instance_id: &str) -> Option<String> {
        let slot = self.locks.get(instance_id)?;
        let guard = slot.lock();
        guard.as_ref().map(|e| e.reason.clone())
    }

    /// Returns `Some((instance_id, reason))` if ANY instance currently holds an exclusive lock.
    pub fn has_any_active_lock(&self) -> Option<(String, String)> {
        for entry in self.locks.iter() {
            let guard = entry.value().lock();
            if let Some(active) = guard.as_ref() {
                return Some((entry.key().clone(), active.reason.clone()));
            }
        }
        None
    }

    /// Evicts an idle lock slot after an instance is deleted so `locks` never retains deleted IDs.
    pub fn remove_instance_slot(&self, instance_id: &str) {
        self.locks.remove_if(instance_id, |_, slot| {
            Arc::strong_count(slot) == 1 && slot.lock().is_none()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn allows_task_local_reentrancy_and_blocks_external_task() {
        let manager = InstanceLockManager::new();
        let owner = Uuid::now_v7();

        manager
            .scope_owner(owner, async {
                let _outer = manager
                    .try_acquire("inst-1", "正在安装整合包")
                    .expect("outer lock should succeed");

                // Re-entrant call inside same owner task must succeed without deadlock.
                {
                    let _inner = manager
                        .try_acquire("inst-1", "内部写入模组文件")
                        .expect("re-entrant lock should succeed");
                }
                assert!(manager.lock_reason("inst-1").is_some());

                // Concurrent external task must fail fast with InstanceBusy.
                let manager_clone = manager.clone();
                let external_err =
                    tokio::spawn(async move { manager_clone.try_acquire("inst-1", "启动游戏") })
                        .await
                        .expect("join");
                assert!(matches!(external_err, Err(AppError::InstanceBusy { .. })));
            })
            .await;

        // After guard drop, external task acquires cleanly.
        assert!(manager.lock_reason("inst-1").is_none());
        let _fresh = manager
            .try_acquire("inst-1", "启动游戏")
            .expect("lock after release should succeed");
    }
}
