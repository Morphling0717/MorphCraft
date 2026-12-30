use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use dashmap::DashMap;
use tokio::sync::Mutex;

/// `ClaimAccount` active-session reference counter & single-flight refresh guard.
///
/// Why this matters:
/// When a player launches two instances using the same Microsoft account, rotating the OAuth
/// token for Instance B while Instance A is already connected to a server can invalidate Instance A's
/// session and kick them offline. While `active_count > 0`, refresh is suppressed unless expired.
#[derive(Clone, Default)]
pub struct AccountClaimRegistry {
    active_claims: Arc<DashMap<String, Arc<AtomicUsize>>>,
    refresh_locks: Arc<DashMap<String, Arc<Mutex<()>>>>,
}

pub struct AccountClaimGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for AccountClaimGuard {
    fn drop(&mut self) {
        let mut cur = self.counter.load(Ordering::Acquire);
        while let Err(actual) = self.counter.compare_exchange_weak(
            cur,
            cur.saturating_sub(1),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            cur = actual;
        }
    }
}

impl AccountClaimRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Acquires a non-blocking session claim for `account_id` while a game process runs.
    pub fn claim(&self, account_id: &str) -> AccountClaimGuard {
        let counter = self
            .active_claims
            .entry(account_id.to_string())
            .or_insert_with(|| Arc::new(AtomicUsize::new(0)))
            .clone();
        counter.fetch_add(1, Ordering::AcqRel);
        AccountClaimGuard { counter }
    }

    pub fn is_in_use(&self, account_id: &str) -> bool {
        self.active_claims
            .get(account_id)
            .is_some_and(|c| c.load(Ordering::Acquire) > 0)
    }

    /// Returns a per-account async mutex to serialize concurrent OAuth token refreshes.
    pub fn refresh_lock(&self, account_id: &str) -> Arc<Mutex<()>> {
        self.refresh_locks
            .entry(account_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// Cleans up lock/counter map entries when an unused account is deleted.
    pub fn remove_account(&self, account_id: &str) {
        self.active_claims
            .remove_if(account_id, |_, c| c.load(Ordering::Acquire) == 0);
        self.refresh_locks.remove(account_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_dual_launch_claims_via_raii_guards() {
        let reg = AccountClaimRegistry::new();
        assert!(!reg.is_in_use("acc-1"));
        let g1 = reg.claim("acc-1");
        let g2 = reg.claim("acc-1");
        assert!(reg.is_in_use("acc-1"));
        drop(g1);
        assert!(reg.is_in_use("acc-1"));
        drop(g2);
        assert!(!reg.is_in_use("acc-1"));
    }
}
