use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;

use super::{AccountSkinAvatarDto, InstanceVisualMediaDto};

const MAX_MCMEDIA_CACHE_TOTAL_BYTES: usize = 6 * 1024 * 1024;
pub const MAX_MCMEDIA_SINGLE_ITEM_BYTES: usize = 64 * 1024;
const MAX_MCMEDIA_CACHE_ENTRIES: usize = 512;

const MAX_CACHED_SKIN_AVATARS: usize = 24;
const MAX_CACHED_VISUAL_SUMMARIES: usize = 64;

struct McmediaCachedItem {
    bytes: Arc<Vec<u8>>,
    mime: &'static str,
    cache_control: &'static str,
    last_hit_tick: u64,
}

struct McmediaInner {
    total_bytes: usize,
    entries: HashMap<String, McmediaCachedItem>,
}

/// Hard-capped `<= 6.0 MiB` (`<= 64 KiB` per entry, `<= 512` entries) in-memory raster icon cache
/// for `mcmedia://localhost/{cas-icon,catalog-icon,save-icon}/*`.
/// Served synchronously inside `register_asynchronous_uri_scheme_protocol` in `< 20 µs` with
/// zero thread switches and zero filesystem syscalls on cache hits.
pub struct McmediaSmallByteCache {
    tick: AtomicU64,
    inner: Mutex<McmediaInner>,
}

impl Default for McmediaSmallByteCache {
    fn default() -> Self {
        Self::new()
    }
}

impl McmediaSmallByteCache {
    pub fn new() -> Self {
        Self {
            tick: AtomicU64::new(1),
            inner: Mutex::new(McmediaInner {
                total_bytes: 0,
                entries: HashMap::with_capacity(128),
            }),
        }
    }

    pub fn get(&self, key: &str) -> Option<(Arc<Vec<u8>>, &'static str, &'static str)> {
        let now = self.tick.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.inner.lock();
        let entry = guard.entries.get_mut(key)?;
        entry.last_hit_tick = now;
        Some((entry.bytes.clone(), entry.mime, entry.cache_control))
    }

    pub fn insert(
        &self,
        key: String,
        bytes: Vec<u8>,
        mime: &'static str,
        cache_control: &'static str,
    ) {
        let len = bytes.len();
        if len == 0 || len > MAX_MCMEDIA_SINGLE_ITEM_BYTES {
            return;
        }
        let now = self.tick.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.inner.lock();
        if let Some(prev) = guard.entries.remove(&key) {
            guard.total_bytes = guard.total_bytes.saturating_sub(prev.bytes.len());
        }
        while !guard.entries.is_empty()
            && (guard.entries.len() >= MAX_MCMEDIA_CACHE_ENTRIES
                || guard.total_bytes + len > MAX_MCMEDIA_CACHE_TOTAL_BYTES)
        {
            let Some(victim_key) = guard
                .entries
                .iter()
                .min_by_key(|(_, v)| v.last_hit_tick)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(evicted) = guard.entries.remove(&victim_key) {
                guard.total_bytes = guard.total_bytes.saturating_sub(evicted.bytes.len());
            }
        }
        guard.total_bytes += len;
        guard.entries.insert(
            key,
            McmediaCachedItem {
                bytes: Arc::new(bytes),
                mime,
                cache_control,
                last_hit_tick: now,
            },
        );
    }

    pub fn invalidate_prefix(&self, prefix: &str) {
        let mut guard = self.inner.lock();
        let mut removed_bytes = 0usize;
        guard.entries.retain(|k, v| {
            if k.starts_with(prefix) {
                removed_bytes += v.bytes.len();
                false
            } else {
                true
            }
        });
        guard.total_bytes = guard.total_bytes.saturating_sub(removed_bytes);
    }

    #[cfg(test)]
    pub fn total_bytes(&self) -> usize {
        self.inner.lock().total_bytes
    }
}

struct SkinLruEntry {
    dto: AccountSkinAvatarDto,
    last_hit_tick: u64,
}

/// Hard-capped `<= 24` accounts (`~0.8 MiB`) skin avatar cache for instant Player Wardrobe & HUD head rendering.
pub struct SkinAvatarLruCache {
    tick: AtomicU64,
    entries: Mutex<HashMap<String, SkinLruEntry>>,
}

impl Default for SkinAvatarLruCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SkinAvatarLruCache {
    pub fn new() -> Self {
        Self {
            tick: AtomicU64::new(1),
            entries: Mutex::new(HashMap::with_capacity(8)),
        }
    }

    pub fn get(&self, account_key: &str) -> Option<AccountSkinAvatarDto> {
        let now = self.tick.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.entries.lock();
        let item = guard.get_mut(account_key)?;
        item.last_hit_tick = now;
        Some(item.dto.clone())
    }

    pub fn insert(&self, account_key: String, dto: AccountSkinAvatarDto) {
        let now = self.tick.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.entries.lock();
        if !guard.contains_key(&account_key)
            && guard.len() >= MAX_CACHED_SKIN_AVATARS
            && let Some(victim) = guard
                .iter()
                .min_by_key(|(_, v)| v.last_hit_tick)
                .map(|(k, _)| k.clone())
        {
            guard.remove(&victim);
        }
        guard.insert(
            account_key,
            SkinLruEntry {
                dto,
                last_hit_tick: now,
            },
        );
    }

    pub fn invalidate(&self, account_key: &str) {
        self.entries.lock().remove(account_key);
    }

    pub fn clear(&self) {
        self.entries.lock().clear();
    }
}

struct MediaSummaryEntry {
    stamp: (u64, u64, u64),
    dto: InstanceVisualMediaDto,
}

/// Bounded `<= 64` instances summary cache keyed by `(saves_dir_mtime_ms, enabled_mod_count, icons_sig)`.
pub struct VisualMediaSummaryCache {
    entries: Mutex<HashMap<String, MediaSummaryEntry>>,
}

impl Default for VisualMediaSummaryCache {
    fn default() -> Self {
        Self::new()
    }
}

impl VisualMediaSummaryCache {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::with_capacity(16)),
        }
    }

    pub fn get(&self, instance_id: &str, stamp: (u64, u64, u64)) -> Option<InstanceVisualMediaDto> {
        let guard = self.entries.lock();
        let hit = guard.get(instance_id)?;
        (hit.stamp == stamp).then(|| hit.dto.clone())
    }

    pub fn insert(&self, instance_id: String, stamp: (u64, u64, u64), dto: InstanceVisualMediaDto) {
        let mut guard = self.entries.lock();
        if !guard.contains_key(&instance_id) && guard.len() >= MAX_CACHED_VISUAL_SUMMARIES {
            guard.clear();
        }
        guard.insert(instance_id, MediaSummaryEntry { stamp, dto });
    }

    pub fn invalidate(&self, instance_id: &str) {
        self.entries.lock().remove(instance_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcmedia_byte_cache_enforces_single_entry_and_total_byte_caps() {
        let cache = McmediaSmallByteCache::new();
        // Oversized (> 64 KiB) entry is ignored so screenshots never bloat RAM
        cache.insert(
            "screenshot/inst/big.png".to_string(),
            vec![1u8; MAX_MCMEDIA_SINGLE_ITEM_BYTES + 1],
            "image/png",
            "public, max-age=300",
        );
        assert_eq!(cache.total_bytes(), 0);

        // Insert 120 * 60 KiB = 7.2 MiB -> strictly evicted below 6.0 MiB ceiling
        for i in 0..120 {
            cache.insert(
                format!("cas-icon/{i:040x}"),
                vec![7u8; 60 * 1024],
                "image/png",
                "public, max-age=31536000, immutable",
            );
            assert!(cache.total_bytes() <= MAX_MCMEDIA_CACHE_TOTAL_BYTES);
        }
        assert!(cache.get(&format!("cas-icon/{:040x}", 119)).is_some());
        assert!(cache.get(&format!("cas-icon/{:040x}", 0)).is_none());
    }
}
