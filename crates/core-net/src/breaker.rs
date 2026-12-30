use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::mirror::UpstreamPool;

const EDGE_QUARANTINE_THRESHOLD: u32 = 2;
const EDGE_QUARANTINE_TTL: Duration = Duration::from_secs(90);

/// Per-pool polite concurrency + AIMD circuit breaker + BMCLAPI 35ms connection pacing
/// + ephemeral OpenBMCLAPI community edge host quarantine.
#[derive(Clone)]
pub struct PoolGateManager {
    pools: Arc<HashMap<UpstreamPool, Arc<PoolState>>>,
    dead_edge_hosts: Arc<DashMap<String, (u32, Instant)>>,
}

struct PoolState {
    hard_limit: usize,
    min_pacing: Duration,
    allow_range_chunking: bool,
    semaphore: Arc<Semaphore>,
    inner: Mutex<PoolInner>,
}

struct PoolInner {
    soft_limit: usize,
    in_flight: usize,
    last_connect_at: Option<Instant>,
    cooldown_until: Option<Instant>,
    consecutive_429: u32,
    consecutive_failures: u32,
    aimd_success_acc: usize,
    success_count: u64,
    failure_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PoolHealthSnapshot {
    pub pool: UpstreamPool,
    pub soft_limit: u32,
    pub hard_limit: u32,
    pub cooling_down: bool,
    pub success_count: u32,
    pub failure_count: u32,
}

pub struct PoolLease {
    _permit: OwnedSemaphorePermit,
    state: Arc<PoolState>,
}

impl Drop for PoolLease {
    fn drop(&mut self) {
        let mut inner = self.state.inner.lock();
        inner.in_flight = inner.in_flight.saturating_sub(1);
    }
}

impl Default for PoolGateManager {
    fn default() -> Self {
        Self::new(24)
    }
}

/// Normalizes an OpenBMCLAPI volunteer edge authority (`host[:port]`) consistently across
/// quarantine queries, failure recording, and success clearing. Returns `None` for empty strings
/// or BMCLAPI control-plane hosts (`bangbang93.com` / `*.bangbang93.com`).
fn normalize_edge_authority(authority: &str) -> Option<String> {
    let trimmed = authority.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return None;
    }
    let (host, port) = if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some((h, after)) = rest.split_once(']') {
            let p = after
                .strip_prefix(':')
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(443);
            (format!("[{h}]"), p)
        } else {
            (trimmed.clone(), 443)
        }
    } else if let Some((h, p_str)) = trimmed.rsplit_once(':')
        && !h.contains(':')
        && let Ok(p) = p_str.parse::<u16>()
    {
        (h.to_string(), p)
    } else {
        (trimmed, 443)
    };

    if host.is_empty() || host == "bangbang93.com" || host.ends_with(".bangbang93.com") {
        return None;
    }
    Some(format!("{host}:{port}"))
}

impl PoolGateManager {
    pub fn new(bmclapi_max_concurrency: usize) -> Self {
        let bmcl_cap = bmclapi_max_concurrency.clamp(4, 32);
        let mut map = HashMap::new();
        map.insert(
            UpstreamPool::Bmclapi,
            Arc::new(PoolState::new(bmcl_cap, Duration::from_millis(35), false)),
        );
        map.insert(
            UpstreamPool::Mcim,
            Arc::new(PoolState::new(16, Duration::from_millis(20), false)),
        );
        map.insert(
            UpstreamPool::Official,
            Arc::new(PoolState::new(24, Duration::ZERO, true)),
        );
        map.insert(
            UpstreamPool::MavenMirror,
            Arc::new(PoolState::new(16, Duration::from_millis(15), true)),
        );
        map.insert(
            UpstreamPool::JavaMirror,
            Arc::new(PoolState::new(8, Duration::from_millis(20), true)),
        );
        Self {
            pools: Arc::new(map),
            dead_edge_hosts: Arc::new(DashMap::new()),
        }
    }

    pub fn is_edge_host_quarantined(&self, authority: &str) -> bool {
        let Some(key) = normalize_edge_authority(authority) else {
            return false;
        };
        let now = Instant::now();
        if let Some(entry) = self.dead_edge_hosts.get(&key) {
            let (fails, until) = *entry.value();
            if now < until {
                return fails >= EDGE_QUARANTINE_THRESHOLD;
            }
            drop(entry);
            self.dead_edge_hosts.remove(&key);
        }
        false
    }

    pub fn record_edge_host_failure(&self, authority: &str) {
        let Some(key) = normalize_edge_authority(authority) else {
            return;
        };
        let now = Instant::now();
        if self.dead_edge_hosts.len() > 128 {
            self.dead_edge_hosts.retain(|_, (_, until)| now < *until);
        }
        self.dead_edge_hosts
            .entry(key)
            .and_modify(|(fails, until)| {
                if now >= *until {
                    *fails = 1;
                } else {
                    *fails = fails.saturating_add(1);
                }
                *until = now + EDGE_QUARANTINE_TTL;
            })
            .or_insert((1, now + EDGE_QUARANTINE_TTL));
    }

    pub fn record_edge_host_success(&self, authority: &str) {
        if let Some(key) = normalize_edge_authority(authority) {
            self.dead_edge_hosts.remove(&key);
        }
    }

    pub fn is_cooling_down(&self, pool: UpstreamPool) -> bool {
        let Some(st) = self.pools.get(&pool) else {
            return false;
        };
        let inner = st.inner.lock();
        inner
            .cooldown_until
            .is_some_and(|until| Instant::now() < until)
    }

    pub fn allows_range_chunking(&self, pool: UpstreamPool) -> bool {
        self.pools
            .get(&pool)
            .is_some_and(|st| st.allow_range_chunking)
    }

    pub async fn acquire(&self, pool: UpstreamPool) -> PoolLease {
        let state = self
            .pools
            .get(&pool)
            .expect("all UpstreamPool variants initialized")
            .clone();

        loop {
            let permit = state
                .semaphore
                .clone()
                .acquire_owned()
                .await
                .expect("semaphore never closed");

            let (can_proceed, sleep_for) = {
                let mut inner = state.inner.lock();
                if inner.in_flight >= inner.soft_limit {
                    (false, Duration::from_millis(25))
                } else {
                    let wait = if state.min_pacing > Duration::ZERO {
                        let now = Instant::now();
                        match inner.last_connect_at {
                            Some(prev) => {
                                let next_allowed = prev + state.min_pacing;
                                if next_allowed > now {
                                    inner.last_connect_at = Some(next_allowed);
                                    next_allowed - now
                                } else {
                                    inner.last_connect_at = Some(now);
                                    Duration::ZERO
                                }
                            }
                            None => {
                                inner.last_connect_at = Some(now);
                                Duration::ZERO
                            }
                        }
                    } else {
                        Duration::ZERO
                    };
                    inner.in_flight += 1;
                    (true, wait)
                }
            };

            if can_proceed {
                let lease = PoolLease {
                    _permit: permit,
                    state,
                };
                if sleep_for > Duration::ZERO {
                    tokio::time::sleep(sleep_for).await;
                }
                return lease;
            }
            drop(permit);
            tokio::time::sleep(sleep_for).await;
        }
    }

    pub async fn pace_control_hop(&self, pool: UpstreamPool) {
        let Some(state) = self.pools.get(&pool) else {
            return;
        };
        if state.min_pacing == Duration::ZERO {
            return;
        }
        let wait = {
            let mut inner = state.inner.lock();
            let now = Instant::now();
            match inner.last_connect_at {
                Some(prev) => {
                    let next_allowed = prev + state.min_pacing;
                    if next_allowed > now {
                        inner.last_connect_at = Some(next_allowed);
                        next_allowed - now
                    } else {
                        inner.last_connect_at = Some(now);
                        Duration::ZERO
                    }
                }
                None => {
                    inner.last_connect_at = Some(now);
                    Duration::ZERO
                }
            }
        };
        if wait > Duration::ZERO {
            tokio::time::sleep(wait).await;
        }
    }

    pub fn record_success(&self, pool: UpstreamPool) {
        if let Some(st) = self.pools.get(&pool) {
            let mut inner = st.inner.lock();
            inner.success_count = inner.success_count.saturating_add(1);
            if inner.cooldown_until.is_some_and(|u| Instant::now() < u) {
                return;
            }
            inner.consecutive_429 = 0;
            inner.consecutive_failures = 0;
            if inner.soft_limit < st.hard_limit {
                inner.aimd_success_acc += 1;
                if inner.aimd_success_acc >= inner.soft_limit.max(1) {
                    inner.soft_limit += 1;
                    inner.aimd_success_acc = 0;
                }
            }
        }
    }

    pub fn record_rate_limited(&self, pool: UpstreamPool, retry_after_secs: Option<u64>) {
        if let Some(st) = self.pools.get(&pool) {
            let mut inner = st.inner.lock();
            inner.failure_count = inner.failure_count.saturating_add(1);
            inner.consecutive_429 = inner.consecutive_429.saturating_add(1);
            inner.soft_limit = (inner.soft_limit / 2).max(4);
            inner.aimd_success_acc = 0;
            let default_backoff = (15u64 * (1u64 << inner.consecutive_429.min(3))).min(120);
            let secs = retry_after_secs.unwrap_or(default_backoff).clamp(2, 180);
            inner.cooldown_until = Some(Instant::now() + Duration::from_secs(secs));
        }
    }

    pub fn record_transient_failure(&self, pool: UpstreamPool) {
        if let Some(st) = self.pools.get(&pool) {
            let mut inner = st.inner.lock();
            inner.failure_count = inner.failure_count.saturating_add(1);
            inner.consecutive_failures = inner.consecutive_failures.saturating_add(1);
            if inner.consecutive_failures >= 5 {
                inner.cooldown_until = Some(Instant::now() + Duration::from_secs(20));
                inner.consecutive_failures = 0;
            }
        }
    }

    pub fn snapshots(&self) -> Vec<PoolHealthSnapshot> {
        let now = Instant::now();
        let mut out: Vec<_> = self
            .pools
            .iter()
            .map(|(&pool, st)| {
                let inner = st.inner.lock();
                PoolHealthSnapshot {
                    pool,
                    soft_limit: inner.soft_limit as u32,
                    hard_limit: st.hard_limit as u32,
                    cooling_down: inner.cooldown_until.is_some_and(|u| now < u),
                    success_count: inner.success_count.min(u64::from(u32::MAX)) as u32,
                    failure_count: inner.failure_count.min(u64::from(u32::MAX)) as u32,
                }
            })
            .collect();
        out.sort_by_key(|s| s.pool as u8);
        out
    }
}

impl PoolState {
    fn new(hard_limit: usize, min_pacing: Duration, allow_range_chunking: bool) -> Self {
        Self {
            hard_limit,
            min_pacing,
            allow_range_chunking,
            semaphore: Arc::new(Semaphore::new(hard_limit)),
            inner: Mutex::new(PoolInner {
                soft_limit: hard_limit,
                in_flight: 0,
                last_connect_at: None,
                cooldown_until: None,
                consecutive_429: 0,
                consecutive_failures: 0,
                aimd_success_acc: 0,
                success_count: 0,
                failure_count: 0,
            }),
        }
    }
}
