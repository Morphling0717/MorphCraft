use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use core_net::{MCIM_ROOT, MirrorPreference, NetClient};
use core_types::{atomic_write_json, unix_timestamp_ms};
use dashmap::{DashMap, DashSet};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::models::PlatformSource;

const TRANSLATE_SOFT_TIMEOUT: Duration = Duration::from_millis(1200);
const TRANSLATE_COOLDOWN_MS: u64 = 180_000;
const MAX_POSITIVE_CACHE_ENTRIES: usize = 4096;
const MAX_NEGATIVE_CACHE_ENTRIES: usize = 4096;

static TRANSLATE_COOLDOWN_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static DIRTY_NEW_TRANSLATIONS: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Serialize)]
struct ModrinthTranslateReq<'a> {
    project_ids: &'a [String],
}

#[derive(Debug, Serialize)]
struct CurseForgeTranslateReq {
    modids: Vec<u64>,
}

#[derive(Debug, Deserialize)]
struct McimTranslationEntry {
    #[serde(default, alias = "project_id")]
    project_id: Option<String>,
    #[serde(default, alias = "modId", alias = "modid")]
    modid: Option<u64>,
    #[serde(default)]
    translated: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedTranslationStore {
    #[serde(default)]
    modrinth: HashMap<String, String>,
    #[serde(default)]
    curseforge: HashMap<String, String>,
}

/// Positive-only Chinese translation map (`<= 4096` non-empty entries).
/// Never cleared wholesale on overflow — evicts ~10% so persisted disk translations stay intact!
fn positive_translation_cache() -> &'static DashMap<(PlatformSource, String), String> {
    static CACHE: OnceLock<DashMap<(PlatformSource, String), String>> = OnceLock::new();
    CACHE.get_or_init(DashMap::new)
}

/// Session-only negative cache (`<= 4096` untranslated IDs, never written to disk).
fn negative_translation_cache() -> &'static DashSet<(PlatformSource, String)> {
    static NEG: OnceLock<DashSet<(PlatformSource, String)>> = OnceLock::new();
    NEG.get_or_init(DashSet::new)
}

fn persist_mutex() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn insert_positive_bounded(platform: PlatformSource, id: String, zh: String) -> bool {
    if zh.is_empty() {
        return false;
    }
    let cache = positive_translation_cache();
    if cache.len() >= MAX_POSITIVE_CACHE_ENTRIES && !cache.contains_key(&(platform, id.clone())) {
        let evict_target = (MAX_POSITIVE_CACHE_ENTRIES / 10).max(1);
        let victims: Vec<(PlatformSource, String)> = cache
            .iter()
            .take(evict_target)
            .map(|e| e.key().clone())
            .collect();
        for k in victims {
            cache.remove(&k);
        }
    }
    let prev = cache.insert((platform, id.clone()), zh.clone());
    negative_translation_cache().remove(&(platform, id));
    prev.as_deref() != Some(zh.as_str())
}

fn insert_negative_bounded(platform: PlatformSource, id: String) {
    if positive_translation_cache().contains_key(&(platform, id.clone())) {
        return;
    }
    let neg = negative_translation_cache();
    if neg.len() >= MAX_NEGATIVE_CACHE_ENTRIES {
        let evict_target = (MAX_NEGATIVE_CACHE_ENTRIES / 4).max(1);
        let victims: Vec<(PlatformSource, String)> =
            neg.iter().take(evict_target).map(|k| k.clone()).collect();
        for k in victims {
            neg.remove(&k);
        }
    }
    neg.insert((platform, id));
}

/// Hydrates the in-memory MCIM Chinese summary cache from disk at launcher startup so
/// default Download pages and popular mods have `0ms` Chinese summaries across restarts.
pub fn load_persisted_mcim_translations(path: &Path) {
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let Ok(store) = serde_json::from_slice::<PersistedTranslationStore>(&bytes) else {
        return;
    };
    for (id, zh) in store.modrinth {
        let trimmed = zh.trim().to_string();
        if !trimmed.is_empty() {
            let _ = insert_positive_bounded(PlatformSource::Modrinth, id, trimmed);
        }
    }
    for (id, zh) in store.curseforge {
        let trimmed = zh.trim().to_string();
        if !trimmed.is_empty() {
            let _ = insert_positive_bounded(PlatformSource::CurseForge, id, trimmed);
        }
    }
}

/// Atomically persists non-empty MCIM Chinese summary translations to disk (`<= 4096` entries)
/// using a serialized mutex + unique temp file (`atomic_write_json`), skipping redundant disk
/// writes when no new positive translations arrived.
pub fn persist_mcim_translations(path: &Path) {
    if !DIRTY_NEW_TRANSLATIONS.swap(false, Ordering::AcqRel) && path.is_file() {
        return;
    }
    let _guard = persist_mutex().lock();
    let cache = positive_translation_cache();
    if cache.is_empty() && path.is_file() {
        return;
    }
    let mut store = PersistedTranslationStore::default();
    for entry in cache.iter() {
        let zh = entry.value();
        if zh.is_empty() {
            continue;
        }
        let (platform, id) = entry.key();
        match platform {
            PlatformSource::Modrinth => {
                store.modrinth.insert(id.clone(), zh.clone());
            }
            PlatformSource::CurseForge => {
                store.curseforge.insert(id.clone(), zh.clone());
            }
        }
    }
    if atomic_write_json(path, &store).is_err() {
        DIRTY_NEW_TRANSLATIONS.store(true, Ordering::Release);
    }
}

/// Returns `(cached_non_empty_hits, uncached_missing_ids)` in `0ms` without touching the network.
pub fn peek_cached_mcim_zh_summaries(
    platform: PlatformSource,
    ids: &[String],
) -> (HashMap<String, String>, Vec<String>) {
    let pos = positive_translation_cache();
    let neg = negative_translation_cache();
    let mut hits = HashMap::new();
    let mut missing = Vec::new();
    for id in ids {
        let key = (platform, id.clone());
        if let Some(entry) = pos.get(&key) {
            if !entry.is_empty() {
                hits.insert(id.clone(), entry.clone());
            }
        } else if !neg.contains(&key) && !missing.contains(id) {
            missing.push(id.clone());
        }
    }
    (hits, missing)
}

/// Fetches Chinese AI summary translations from MCIM (`POST /translate/modrinth` or
/// `POST /translate/curseforge`) with bounded positive/negative caching, an isolated `1.2s`
/// soft timeout, and a 3-minute circuit-breaker cooldown.
pub async fn fetch_mcim_zh_summaries(
    net: &NetClient,
    platform: PlatformSource,
    ids: &[String],
) -> HashMap<String, String> {
    let (mut out, missing) = peek_cached_mcim_zh_summaries(platform, ids);
    if ids.is_empty()
        || missing.is_empty()
        || net.mirror_preference() == MirrorPreference::OfficialOnly
    {
        return out;
    }

    let now = unix_timestamp_ms();
    if now < TRANSLATE_COOLDOWN_UNTIL_MS.load(Ordering::Relaxed) {
        return out;
    }

    let (endpoint, payload) = match platform {
        PlatformSource::Modrinth => {
            let Ok(bytes) = serde_json::to_vec(&ModrinthTranslateReq {
                project_ids: &missing,
            }) else {
                return out;
            };
            (format!("{MCIM_ROOT}/translate/modrinth"), bytes)
        }
        PlatformSource::CurseForge => {
            let modids: Vec<u64> = missing
                .iter()
                .filter_map(|s| s.parse::<u64>().ok())
                .collect();
            if modids.is_empty() {
                return out;
            }
            let Ok(bytes) = serde_json::to_vec(&CurseForgeTranslateReq { modids }) else {
                return out;
            };
            (format!("{MCIM_ROOT}/translate/curseforge"), bytes)
        }
    };

    let resp_res = net
        .send_request_with_proxy_bypass(
            false,
            TRANSLATE_SOFT_TIMEOUT,
            "MCIM 批量中文简介翻译",
            |client| {
                client
                    .post(&endpoint)
                    .header("Content-Type", "application/json")
                    .body(payload.clone())
            },
        )
        .await;

    let Ok(resp) = resp_res else {
        TRANSLATE_COOLDOWN_UNTIL_MS
            .store(now.saturating_add(TRANSLATE_COOLDOWN_MS), Ordering::Relaxed);
        debug!(platform = ?platform, "MCIM translation timed out/errored; entering 180s soft cooldown");
        return out;
    };

    if !resp.status().is_success() {
        TRANSLATE_COOLDOWN_UNTIL_MS
            .store(now.saturating_add(TRANSLATE_COOLDOWN_MS), Ordering::Relaxed);
        debug!(
            platform = ?platform,
            status = resp.status().as_u16(),
            "MCIM translation returned non-200; entering 180s soft cooldown"
        );
        return out;
    }

    let Ok(body_bytes) = core_net::read_bounded_bytes(
        resp,
        2 * 1024 * 1024,
        TRANSLATE_SOFT_TIMEOUT,
        "mcim_translate",
    )
    .await
    else {
        TRANSLATE_COOLDOWN_UNTIL_MS
            .store(now.saturating_add(TRANSLATE_COOLDOWN_MS), Ordering::Relaxed);
        return out;
    };

    let Ok(entries) = serde_json::from_slice::<Vec<McimTranslationEntry>>(&body_bytes) else {
        return out;
    };

    let mut returned_ids = std::collections::HashSet::with_capacity(entries.len());
    let mut added_any = false;
    for item in entries {
        let id_opt = match platform {
            PlatformSource::Modrinth => item.project_id,
            PlatformSource::CurseForge => item.modid.map(|n| n.to_string()),
        };
        if let Some(id) = id_opt {
            let trimmed = item.translated.unwrap_or_default().trim().to_string();
            returned_ids.insert(id.clone());
            if !trimmed.is_empty() {
                if insert_positive_bounded(platform, id.clone(), trimmed.clone()) {
                    added_any = true;
                }
                out.insert(id, trimmed);
            } else {
                insert_negative_bounded(platform, id);
            }
        }
    }
    if added_any {
        DIRTY_NEW_TRANSLATIONS.store(true, Ordering::Release);
    }

    for id in missing {
        if !returned_ids.contains(&id) {
            insert_negative_bounded(platform, id);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_cache_never_wipes_positive_translations_or_persists_empty_strings() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("mcim_zh_summaries_v1.json");

        for i in 0..(MAX_POSITIVE_CACHE_ENTRIES + 64) {
            let _ = insert_positive_bounded(
                PlatformSource::Modrinth,
                format!("proj-{i}"),
                format!("中文简介 {i}"),
            );
        }
        DIRTY_NEW_TRANSLATIONS.store(true, Ordering::Release);
        for i in 0..(MAX_NEGATIVE_CACHE_ENTRIES + 128) {
            insert_negative_bounded(PlatformSource::CurseForge, format!("{}", 900_000 + i));
        }

        assert!(positive_translation_cache().len() >= (MAX_POSITIVE_CACHE_ENTRIES * 8) / 10);
        persist_mcim_translations(&file);

        let saved: PersistedTranslationStore =
            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert!(saved.modrinth.len() >= (MAX_POSITIVE_CACHE_ENTRIES * 8) / 10);
        assert!(saved.curseforge.values().all(|v| !v.is_empty()));
    }
}
