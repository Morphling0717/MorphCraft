use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use core_net::{MCIM_ROOT, MirrorPreference, NetClient};
use core_types::unix_timestamp_ms;
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::models::PlatformSource;

const TRANSLATE_SOFT_TIMEOUT: Duration = Duration::from_millis(1200);
const TRANSLATE_COOLDOWN_MS: u64 = 180_000;
const MAX_CACHE_ENTRIES: usize = 4096;

static TRANSLATE_COOLDOWN_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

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

fn translation_cache() -> &'static DashMap<(PlatformSource, String), String> {
    static CACHE: OnceLock<DashMap<(PlatformSource, String), String>> = OnceLock::new();
    CACHE.get_or_init(DashMap::new)
}

/// Fetches Chinese AI summary translations from MCIM (`POST /translate/modrinth` or
/// `POST /translate/curseforge`) with in-memory caching, an isolated `1.2s` soft timeout
/// (never poisoning `UpstreamPool::Mcim` gates!), and a 3-minute circuit-breaker cooldown
/// so upstream translation outages add 0ms latency to subsequent searches.
pub async fn fetch_mcim_zh_summaries(
    net: &NetClient,
    platform: PlatformSource,
    ids: &[String],
) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if ids.is_empty() || net.mirror_preference() == MirrorPreference::OfficialOnly {
        return out;
    }

    let cache = translation_cache();
    let mut missing = Vec::new();
    for id in ids {
        if let Some(hit) = cache.get(&(platform, id.clone())) {
            if !hit.is_empty() {
                out.insert(id.clone(), hit.clone());
            }
        } else if !missing.contains(id) {
            missing.push(id.clone());
        }
    }

    if missing.is_empty() {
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

    if cache.len() > MAX_CACHE_ENTRIES {
        cache.clear();
    }
    let mut returned_ids = std::collections::HashSet::with_capacity(entries.len());
    for item in entries {
        let id_opt = match platform {
            PlatformSource::Modrinth => item.project_id,
            PlatformSource::CurseForge => item.modid.map(|n| n.to_string()),
        };
        if let Some(id) = id_opt {
            let trimmed = item.translated.unwrap_or_default().trim().to_string();
            returned_ids.insert(id.clone());
            cache.insert((platform, id.clone()), trimmed.clone());
            if !trimmed.is_empty() {
                out.insert(id, trimmed);
            }
        }
    }
    // Negative-cache missing IDs omitted by a 200 OK response so repeated pagination/refreshes
    // don't keep sending the same untranslated IDs to MCIM.
    for id in missing {
        if !returned_ids.contains(&id) {
            cache.insert((platform, id), String::new());
        }
    }

    out
}
