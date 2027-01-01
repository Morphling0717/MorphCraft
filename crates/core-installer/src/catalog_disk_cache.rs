use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, UNIX_EPOCH};

use core_types::{atomic_write_json, unix_timestamp_ms};
use parking_lot::Mutex;
use serde::Serialize;
use serde::de::DeserializeOwned;

pub(crate) const CATALOG_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
const CATALOG_FRESH_MS: u64 = 10 * 60 * 1000;
const MAX_DISK_MANIFEST_FILES: usize = 96;

static CATALOG_DISK_DIR: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();
static INFLIGHT_BG_REFRESHES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static DISK_WRITE_COUNTER: AtomicUsize = AtomicUsize::new(0);

#[derive(serde::Serialize, serde::Deserialize)]
struct DiskCatalogEnvelope<T> {
    saved_at_ms: u64,
    data: T,
}

/// Configures `<store_dir>/caches/manifests` so Minecraft version manifests and loader version
/// catalogs persist across restarts (`~1 ms` cold-boot SWR + 100% offline browsing).
pub fn set_installer_catalog_cache_dir(dir: PathBuf) {
    let lock = CATALOG_DISK_DIR.get_or_init(|| RwLock::new(None));
    if let Ok(mut guard) = lock.write() {
        *guard = Some(dir);
    }
}

fn configured_disk_dir() -> Option<PathBuf> {
    let lock = CATALOG_DISK_DIR.get()?;
    lock.read().ok().and_then(|g| g.clone())
}

pub(crate) struct BgRefreshGuard {
    key: String,
}

impl Drop for BgRefreshGuard {
    fn drop(&mut self) {
        if let Some(set) = INFLIGHT_BG_REFRESHES.get() {
            set.lock().remove(&self.key);
        }
    }
}

pub(crate) fn try_claim_bg_refresh(file_name: &str) -> Option<BgRefreshGuard> {
    let lock = INFLIGHT_BG_REFRESHES.get_or_init(|| Mutex::new(HashSet::new()));
    let mut guard = lock.lock();
    if guard.insert(file_name.to_string()) {
        Some(BgRefreshGuard {
            key: file_name.to_string(),
        })
    } else {
        None
    }
}

/// Reads a persisted catalog JSON snapshot on Tokio's blocking pool, returning `(data, is_stale)`.
pub(crate) async fn read_disk_catalog_snapshot<T>(file_name: &str) -> Option<(T, bool)>
where
    T: DeserializeOwned + Send + 'static,
{
    let dir = configured_disk_dir()?;
    let path = dir.join(file_name);
    tokio::task::spawn_blocking(move || {
        let raw = fs::read_to_string(&path).ok()?;
        let env: DiskCatalogEnvelope<T> = serde_json::from_str(&raw).ok()?;
        let age_ms = unix_timestamp_ms().saturating_sub(env.saved_at_ms);
        Some((env.data, age_ms > CATALOG_FRESH_MS))
    })
    .await
    .ok()
    .flatten()
}

/// Atomically persists a catalog JSON snapshot on Tokio's blocking pool and prunes old files
/// every 16 writes to cap total disk footprint at `<= 96` files.
pub(crate) async fn write_disk_catalog_snapshot<T>(file_name: String, data: T)
where
    T: Serialize + Send + 'static,
{
    let Some(dir) = configured_disk_dir() else {
        return;
    };
    let should_prune = DISK_WRITE_COUNTER
        .fetch_add(1, Ordering::Relaxed)
        .is_multiple_of(16);
    let _ = tokio::task::spawn_blocking(move || {
        let _ = fs::create_dir_all(&dir);
        let path = dir.join(file_name);
        let env = DiskCatalogEnvelope {
            saved_at_ms: unix_timestamp_ms(),
            data,
        };
        let _ = atomic_write_json(&path, &env);
        if should_prune && let Ok(rd) = fs::read_dir(&dir) {
            let mut files: Vec<(u128, PathBuf)> = rd
                .flatten()
                .filter_map(|e| {
                    let p = e.path();
                    if p.extension().and_then(|s| s.to_str()) != Some("json") {
                        return None;
                    }
                    let meta = e.metadata().ok()?;
                    if !meta.is_file() {
                        return None;
                    }
                    let ts = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    Some((ts, p))
                })
                .collect();
            if files.len() > MAX_DISK_MANIFEST_FILES {
                files.sort_by_key(|(ts, _)| *ts);
                let excess = files.len() - MAX_DISK_MANIFEST_FILES;
                for (_, victim) in files.into_iter().take(excess) {
                    let _ = fs::remove_file(victim);
                }
            }
        }
    })
    .await;
}
