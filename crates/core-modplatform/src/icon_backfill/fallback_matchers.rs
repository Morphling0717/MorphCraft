use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use core_db::CasBlobRow;
use core_storage::{
    blob_path_for_sha256, extract_representative_item_sprite_bytes, store_icon_png,
};
use core_types::{AppError, AppResult};
use futures_util::stream::{self, StreamExt};
use sha2::{Digest, Sha256};
use tracing::debug;
use url::Url;

use crate::curseforge::CurseForgeClient;
use crate::mcmod_dict::{McmodDictionary, McmodEntry};
use crate::models::{ResourceKind, SearchSortOrder};
use crate::modrinth::ModrinthClient;

const SEARCH_CONCURRENCY: usize = 6;
const SINGLE_SEARCH_TIMEOUT: Duration = Duration::from_secs(5);
const TOTAL_SEARCH_BUDGET: Duration = Duration::from_secs(12);
const MAX_LOCAL_CACHED_ICON_BYTES: u64 = 1_572_864;

/// Normalizes Modrinth / CurseForge / MCIM mirror icon URLs into a single canonical 64-hex SHA-256
/// shared by `catalog_icons_v1/<hash>.bin` and Stage-4A zero-network local icon backfill reuse.
pub fn canonical_catalog_icon_hash(raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let canonical = if let Ok(parsed) = Url::parse(trimmed) {
        if parsed.scheme() != "https" && parsed.scheme() != "http" {
            return None;
        }
        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        let path_and_query = match parsed.query() {
            Some(q) => format!("{}?{q}", parsed.path()),
            None => parsed.path().to_string(),
        };
        if (host == "mod.mcimirror.top" || host == "cdn.modrinth.com")
            && path_and_query.starts_with("/data/")
        {
            format!("mr:{path_and_query}")
        } else if (host == "mod.mcimirror.top"
            || host == "mediafilez.forgecdn.net"
            || host == "media.forgecdn.net")
            && path_and_query.starts_with("/avatars/")
        {
            format!("cf:{path_and_query}")
        } else {
            trimmed.to_string()
        }
    } else {
        return None;
    };

    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    Some(hex::encode(hasher.finalize()))
}

pub(super) fn try_store_from_local_catalog_icon_cache(
    store_dir: &Path,
    raw_url: &str,
) -> Option<String> {
    let hash = canonical_catalog_icon_hash(raw_url)?;
    let cached_path = store_dir
        .join("caches")
        .join("catalog_icons_v1")
        .join(format!("{hash}.bin"));
    let meta = fs::symlink_metadata(&cached_path).ok()?;
    if !meta.is_file()
        || meta.file_type().is_symlink()
        || meta.len() < 16
        || meta.len() > MAX_LOCAL_CACHED_ICON_BYTES
    {
        return None;
    }
    let bytes = fs::read(&cached_path).ok()?;
    store_icon_png(store_dir, &bytes)
}

#[derive(Debug, Clone, Default)]
pub(super) struct DictHint {
    pub modrinth_slug: Option<String>,
    pub curseforge_slug: Option<String>,
    pub english_query: Option<String>,
}

pub(super) fn compact_alnum(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Cleans mod/shader names and filename stems (e.g. `"Solas Shader V3.4"` -> `"Solas Shader"`,
/// `"Eclipse-Shader-Unstable"` -> `"Eclipse Shader"`, `"EpicFight Nightfall"` -> `"EpicFight Nightfall"`).
pub(super) fn clean_display_name_for_search(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_end_matches(".jar")
        .trim_end_matches(".zip")
        .trim_end_matches(".disabled");

    // Strip parenthesized suffixes like `(JEI)` or `(2)` while keeping main title
    let mut no_parens = String::with_capacity(trimmed.len());
    let mut depth = 0usize;
    for ch in trimmed.chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => no_parens.push(ch),
            _ => {}
        }
    }

    let tokens: Vec<&str> = no_parens
        .split(|c: char| c.is_whitespace() || matches!(c, '_' | '-' | '+'))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();

    let mut kept: Vec<&str> = Vec::new();
    for tok in tokens {
        let lower = tok.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "forge"
                | "neoforge"
                | "fabric"
                | "quilt"
                | "all"
                | "universal"
                | "unstable"
                | "release"
                | "beta"
                | "alpha"
                | "fix"
                | "edited"
                | "mod"
                | "mc1"
        ) {
            continue;
        }
        // Stop/skip version-like tokens (`1.20.1`, `v3.4`, `r5.7.1`, `mc1.20.1`, `20.13.0`)
        let stripped_v = lower
            .strip_prefix("mc")
            .or_else(|| lower.strip_prefix('v'))
            .or_else(|| lower.strip_prefix('r'))
            .unwrap_or(&lower);
        let is_version_tok = stripped_v
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
            && stripped_v
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.' || c == 'x');
        if is_version_tok {
            continue;
        }
        kept.push(tok);
    }

    kept.join(" ").trim().to_string()
}

pub(super) fn blob_resource_kind(row: &CasBlobRow) -> ResourceKind {
    match row.resource_type.as_str() {
        "shaderpack" | "shader" => ResourceKind::ShaderPack,
        "resourcepack" => ResourceKind::ResourcePack,
        _ => ResourceKind::Mod,
    }
}

fn entry_to_hint(entry: &McmodEntry) -> DictHint {
    let modrinth_slug = (!entry.modrinth_slug.trim().is_empty())
        .then(|| entry.modrinth_slug.trim().to_ascii_lowercase());
    let curseforge_slug = (!entry.curseforge_slug.trim().is_empty())
        .then(|| entry.curseforge_slug.trim().to_ascii_lowercase());
    let english_query = (!entry.preferred_english_query().is_empty())
        .then(|| entry.preferred_english_query().to_string());
    DictHint {
        modrinth_slug,
        curseforge_slug,
        english_query,
    }
}

/// Stage 2B-1 (Zero-Network): Resolves patched/translated modpack overrides against our embedded
/// 32,000+ `McmodDictionary` by `mod_id` and cleaned display name.
pub(super) fn collect_mcmod_dict_hints(
    rows: &[CasBlobRow],
    mr_id_set: &mut HashSet<String>,
) -> HashMap<String, DictHint> {
    let dict = McmodDictionary::global();
    let mut out = HashMap::new();

    for row in rows {
        if row
            .upstream_project_id
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
        {
            continue;
        }
        if blob_resource_kind(row) != ResourceKind::Mod {
            continue;
        }

        let entry = row
            .mod_id
            .as_deref()
            .and_then(|mid| dict.find_by_mod_id(mid))
            .or_else(|| {
                row.mod_name
                    .as_deref()
                    .and_then(|name| dict.find_by_exact_name(name))
            })
            .or_else(|| {
                row.mod_name.as_deref().and_then(|name| {
                    let cleaned = clean_display_name_for_search(name);
                    (!cleaned.is_empty())
                        .then_some(cleaned)
                        .and_then(|c| dict.find_by_exact_name(&c))
                })
            });

        if let Some(e) = entry {
            let hint = entry_to_hint(e);
            if let Some(ref slug) = hint.modrinth_slug {
                mr_id_set.insert(slug.clone());
            }
            out.insert(row.sha256.clone(), hint);
        }
    }

    out
}

fn strict_hit_matches(
    row: &CasBlobRow,
    hint: Option<&DictHint>,
    clean_name: &str,
    hit_slug: &str,
    hit_title: &str,
) -> bool {
    let hs = compact_alnum(hit_slug);
    let ht = compact_alnum(hit_title);
    if hs.is_empty() && ht.is_empty() {
        return false;
    }

    if let Some(h) = hint {
        if let Some(ref mr_slug) = h.modrinth_slug {
            let ms = compact_alnum(mr_slug);
            if !ms.is_empty() && (hs == ms || ht == ms) {
                return true;
            }
        }
        if let Some(ref cf_slug) = h.curseforge_slug {
            let cs = compact_alnum(cf_slug);
            if !cs.is_empty() && (hs == cs || ht == cs) {
                return true;
            }
        }
    }

    if let Some(mid) = row.mod_id.as_deref().map(compact_alnum)
        && mid.len() >= 3
        && (hs == mid || ht == mid)
    {
        return true;
    }

    let cn = compact_alnum(clean_name);
    if cn.len() >= 4 {
        if hs == cn || ht == cn {
            return true;
        }
        // Tolerate singular/plural & prefix variants on known titles (e.g. "Solas Shader" vs "Solas Shaders",
        // "EpicFight Nightfall" vs "Epic Fight - Nightfall") while rejecting short unrelated words.
        let cn_no_s = cn.strip_suffix('s').unwrap_or(&cn);
        let ht_no_s = ht.strip_suffix('s').unwrap_or(&ht);
        let hs_no_s = hs.strip_suffix('s').unwrap_or(&hs);
        if cn_no_s.len() >= 5 && (ht_no_s == cn_no_s || hs_no_s == cn_no_s) {
            return true;
        }
        if matches!(
            blob_resource_kind(row),
            ResourceKind::ShaderPack | ResourceKind::ResourcePack
        ) && cn.len() >= 6
            && (ht.contains(&cn) || (ht.len() >= 6 && cn.contains(&ht)))
        {
            return true;
        }
    }

    false
}

/// Stage 2B-2: Bounded strict name/slug search icon rescue for patched/translated overrides and
/// shaders whose binary hashes changed. Borrows ONLY `icon_url` without touching `upstream_file_id`.
/// Returns `(resolved_sha256_to_url, all_network_calls_healthy)`.
pub(super) async fn search_fallback_icon_urls(
    mr: &ModrinthClient<'_>,
    cf: &CurseForgeClient<'_>,
    candidates: &[CasBlobRow],
    dict_hints: &HashMap<String, DictHint>,
) -> (HashMap<String, String>, bool) {
    if candidates.is_empty() {
        return (HashMap::new(), true);
    }

    let mut out = HashMap::new();
    let mut all_ok = true;

    let run_fut = stream::iter(candidates.iter().take(24).cloned())
        .map(|row| {
            let hint = dict_hints.get(&row.sha256).cloned();
            async move {
                let kind = blob_resource_kind(&row);
                let raw_name = row
                    .mod_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .or(row.mod_id.as_deref())
                    .unwrap_or("");
                let clean_name = clean_display_name_for_search(raw_name);
                let query = hint
                    .as_ref()
                    .and_then(|h| h.english_query.clone())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| clean_name.clone());

                if query.len() < 3 {
                    return (row.sha256, None, true);
                }

                let mut net_ok = true;
                // 1. Try Modrinth search first (key-free + domestic MCIM hedged)
                match tokio::time::timeout(
                    SINGLE_SEARCH_TIMEOUT,
                    mr.search(kind, &query, None, &[], SearchSortOrder::Relevance, 0, 5),
                )
                .await
                {
                    Ok(Ok((hits, _))) => {
                        for h in hits {
                            if let Some(icon) =
                                h.icon_url.as_deref().filter(|s| !s.trim().is_empty())
                                && strict_hit_matches(
                                    &row,
                                    hint.as_ref(),
                                    &clean_name,
                                    &h.slug,
                                    &h.title,
                                )
                            {
                                return (row.sha256, Some(icon.to_string()), true);
                            }
                        }
                    }
                    _ => {
                        net_ok = false;
                    }
                }

                // 2. Try CurseForge search (`MCIM` 700ms hedged -> Official API Key)
                match tokio::time::timeout(
                    SINGLE_SEARCH_TIMEOUT,
                    cf.search(kind, &query, None, &[], SearchSortOrder::Relevance, 0, 5),
                )
                .await
                {
                    Ok(Ok((hits, _))) => {
                        for h in hits {
                            if let Some(icon) =
                                h.icon_url.as_deref().filter(|s| !s.trim().is_empty())
                                && strict_hit_matches(
                                    &row,
                                    hint.as_ref(),
                                    &clean_name,
                                    &h.slug,
                                    &h.title,
                                )
                            {
                                return (row.sha256, Some(icon.to_string()), true);
                            }
                        }
                    }
                    _ => {
                        net_ok = false;
                    }
                }

                (row.sha256, None, net_ok)
            }
        })
        .buffer_unordered(SEARCH_CONCURRENCY)
        .collect::<Vec<_>>();

    match tokio::time::timeout(TOTAL_SEARCH_BUDGET, run_fut).await {
        Ok(results) => {
            for (sha256, icon_opt, ok) in results {
                if !ok {
                    all_ok = false;
                }
                if let Some(url) = icon_opt {
                    out.insert(sha256, url);
                }
            }
        }
        Err(_) => {
            all_ok = false;
            debug!("Stage 2B search icon rescue reached total time budget");
        }
    }

    (out, all_ok)
}

/// Stage 4B: Post-remote in-JAR representative `1:1` square sprite extraction for private/unpublished
/// custom mods (e.g. modpack-exclusive mods never uploaded to CurseForge or Modrinth).
pub(super) async fn extract_post_remote_representative_sprites(
    store_dir: PathBuf,
    blobs: Vec<CasBlobRow>,
) -> AppResult<Vec<(String, String)>> {
    if blobs.is_empty() {
        return Ok(Vec::new());
    }
    tokio::task::spawn_blocking(move || {
        let workers = blobs.len().clamp(1, 4);
        if workers == 1 {
            let mut hits = Vec::new();
            for row in blobs {
                let blob_path = blob_path_for_sha256(&store_dir, &row.sha256);
                if blob_path.is_file()
                    && let Some(sprite_bytes) =
                        extract_representative_item_sprite_bytes(&blob_path, row.mod_id.as_deref())
                    && let Some(icon_sha1) = store_icon_png(&store_dir, &sprite_bytes)
                {
                    hits.push((row.sha256, icon_sha1));
                }
            }
            return hits;
        }

        let chunk_size = blobs.len().div_ceil(workers);
        std::thread::scope(|s| {
            let mut handles = Vec::with_capacity(workers);
            for chunk in blobs.chunks(chunk_size) {
                let store_ref = &store_dir;
                handles.push(s.spawn(move || {
                    let mut local_hits = Vec::new();
                    for row in chunk {
                        let blob_path = blob_path_for_sha256(store_ref, &row.sha256);
                        if blob_path.is_file()
                            && let Some(sprite_bytes) = extract_representative_item_sprite_bytes(
                                &blob_path,
                                row.mod_id.as_deref(),
                            )
                            && let Some(icon_sha1) = store_icon_png(store_ref, &sprite_bytes)
                        {
                            local_hits.push((row.sha256.clone(), icon_sha1));
                        }
                    }
                    local_hits
                }));
            }
            let mut all_hits = Vec::new();
            for h in handles {
                if let Ok(part) = h.join() {
                    all_hits.extend(part);
                }
            }
            all_hits
        })
    })
    .await
    .map_err(|e| AppError::Internal(format!("包内代表贴图补提线程异常: {e}")))
}
