mod fallback_matchers;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use core_db::{CasBlobRow, Database};
use core_net::{
    CandidateUrl, MirrorPreference, NetClient, UpstreamPool, build_icon_download_candidates,
};
use core_storage::{blob_path_for_sha256, extract_archive_icon_bytes, store_icon_png};
use core_types::{AppError, AppResult, ResolvedAppPaths, unix_timestamp_ms};
use futures_util::stream::{self, StreamExt};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;
use tracing::{debug, info};
use url::Url;

use crate::curseforge::CurseForgeClient;
use crate::modrinth::ModrinthClient;

pub use self::fallback_matchers::canonical_catalog_icon_hash;
use self::fallback_matchers::{
    collect_mcmod_dict_hints, extract_post_remote_representative_sprites,
    search_fallback_icon_urls, try_store_from_local_catalog_icon_cache,
};

const MAX_REMOTE_ICON_BYTES: usize = 1_572_864;
const ICON_FETCH_TIMEOUT: Duration = Duration::from_secs(8);
const CF_BATCH_BUDGET: Duration = Duration::from_secs(20);
const ICON_DOWNLOAD_CONCURRENCY: usize = 20;

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct IconBackfillReport {
    pub local_extracted: u32,
    pub remote_fetched: u32,
    pub marked_no_icon: u32,
    pub remaining_missing: u32,
}

/// Optional deterministic CDN host rewrite used exclusively by integration chaos tests to route
/// `mod.mcimirror.top` / `mediafilez.forgecdn.net` / `cdn.modrinth.com` icon URLs onto local
/// fault-injection servers without touching global OS DNS or hosts files.
#[derive(Debug, Clone)]
pub struct TestIconHostOverride {
    pub mcim_cdn_base: String,
    pub official_cdn_primary_base: String,
    pub official_cdn_secondary_base: Option<String>,
}

fn build_adaptive_icon_candidates(
    raw_url: &str,
    pref: MirrorPreference,
    mcim_degraded: bool,
    test_override: Option<&TestIconHostOverride>,
) -> Vec<CandidateUrl> {
    if let Some(ov) = test_override
        && let Ok(parsed) = Url::parse(raw_url.trim())
    {
        let path_and_query = match parsed.query() {
            Some(q) => format!("{}?{q}", parsed.path()),
            None => parsed.path().to_string(),
        };
        let mut cands = Vec::with_capacity(3);
        let mcim = CandidateUrl {
            url: format!("{}{path_and_query}", ov.mcim_cdn_base.trim_end_matches('/')),
            pool: UpstreamPool::Mcim,
        };
        let off1 = CandidateUrl {
            url: format!(
                "{}{path_and_query}",
                ov.official_cdn_primary_base.trim_end_matches('/')
            ),
            pool: UpstreamPool::Official,
        };
        let off2 = ov
            .official_cdn_secondary_base
            .as_ref()
            .map(|b| CandidateUrl {
                url: format!("{}{path_and_query}", b.trim_end_matches('/')),
                pool: UpstreamPool::Official,
            });
        if pref == MirrorPreference::OfficialOnly {
            cands.push(off1);
            if let Some(c) = off2 {
                cands.push(c);
            }
        } else if mcim_degraded {
            cands.push(off1);
            if let Some(c) = off2 {
                cands.push(c);
            }
            cands.push(mcim);
        } else {
            cands.push(mcim);
            cands.push(off1);
            if let Some(c) = off2 {
                cands.push(c);
            }
        }
        return cands;
    }

    let mut cands = build_icon_download_candidates(raw_url, pref);
    if mcim_degraded && cands.len() >= 2 {
        cands.sort_by_key(|c| u8::from(c.pool == UpstreamPool::Mcim));
    }
    cands
}

/// Five-stage self-healing icon backfill for all CAS blobs referenced by `instance_id`:
/// - Stage 1: Local JAR/ZIP deep re-scan (`0` network bytes — manifest `logoFile`, `../` paths, `icon|logo|pack.*`);
/// - Stage 2A: Reverse `SHA-1` (Modrinth) & `Murmur2` (CurseForge) provenance discovery;
/// - Stage 2B: Embedded 32,000+ `McmodDictionary` (`mod_id`/name -> slug) + strict name/slug search icon rescue
///   for Chinese translated / patched modpack overrides whose binary hashes changed;
/// - Stage 3: Batch project icon URL lookup via domestic `MCIM` `700ms` hedged -> Official API fallback,
///   plus automatic cross-platform Modrinth `SHA-1` icon rescue;
/// - Stage 4A: Streaming 20-way `700ms` hedged parallel download (`MCIM` -> `mediafilez` -> `media.forgecdn.net`);
/// - Stage 4B: Post-remote in-JAR `1:1` square item/skill sprite rescue for private unpublished custom mods.
pub async fn backfill_instance_missing_icons(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    cf_api_key: Option<String>,
    instance_id: &str,
    force_retry: bool,
) -> AppResult<IconBackfillReport> {
    let has_cf_key = cf_api_key.as_deref().is_some_and(|k| !k.trim().is_empty());
    let mr_default = ModrinthClient::new(net);
    let mr_direct = ModrinthClient::with_base_url(net, "https://api.modrinth.com/v2");
    let cf = CurseForgeClient::new(net, cf_api_key);
    backfill_instance_missing_icons_with_clients(
        db,
        paths,
        net,
        &mr_default,
        &mr_direct,
        &cf,
        has_cf_key,
        instance_id,
        force_retry,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn backfill_instance_missing_icons_with_clients(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    mr_default: &ModrinthClient<'_>,
    mr_direct: &ModrinthClient<'_>,
    cf: &CurseForgeClient<'_>,
    has_cf_key: bool,
    instance_id: &str,
    force_retry: bool,
    test_icon_override: Option<&TestIconHostOverride>,
) -> AppResult<IconBackfillReport> {
    let missing = db
        .list_instance_blobs_missing_icons(instance_id, force_retry)
        .await?;
    if missing.is_empty() {
        return Ok(IconBackfillReport::default());
    }

    let mut report = IconBackfillReport::default();

    // STAGE 1: Zero-network local archive manifest/logo re-extraction (4-thread scoped pool + 1 batch tx)
    let store_dir = paths.store_dir.clone();
    let (local_hits, mut still_missing): (Vec<(String, String)>, Vec<CasBlobRow>) =
        tokio::task::spawn_blocking(move || {
            let workers = missing.len().clamp(1, 4);
            if workers == 1 {
                let mut hits = Vec::new();
                let mut rem = Vec::new();
                for row in missing {
                    let blob_path = blob_path_for_sha256(&store_dir, &row.sha256);
                    if blob_path.is_file()
                        && let Some(icon_bytes) =
                            extract_archive_icon_bytes(&blob_path, row.mod_id.as_deref())
                        && let Some(icon_sha1) = store_icon_png(&store_dir, &icon_bytes)
                    {
                        hits.push((row.sha256, icon_sha1));
                    } else {
                        rem.push(row);
                    }
                }
                return (hits, rem);
            }

            let chunk_size = missing.len().div_ceil(workers);
            std::thread::scope(|s| {
                let mut handles = Vec::with_capacity(workers);
                for chunk in missing.chunks(chunk_size) {
                    let store_ref = &store_dir;
                    handles.push(s.spawn(move || {
                        let mut part_hits = Vec::new();
                        let mut part_rem = Vec::new();
                        for row in chunk {
                            let blob_path = blob_path_for_sha256(store_ref, &row.sha256);
                            if blob_path.is_file()
                                && let Some(icon_bytes) =
                                    extract_archive_icon_bytes(&blob_path, row.mod_id.as_deref())
                                && let Some(icon_sha1) = store_icon_png(store_ref, &icon_bytes)
                            {
                                part_hits.push((row.sha256.clone(), icon_sha1));
                            } else {
                                part_rem.push(row.clone());
                            }
                        }
                        (part_hits, part_rem)
                    }));
                }
                let mut hits = Vec::new();
                let mut rem = Vec::new();
                for h in handles {
                    if let Ok((ph, pr)) = h.join() {
                        hits.extend(ph);
                        rem.extend(pr);
                    }
                }
                (hits, rem)
            })
        })
        .await
        .map_err(|e| AppError::Internal(format!("本地图标补提线程异常: {e}")))?;

    if !local_hits.is_empty() {
        db.set_cas_blob_icons_batch(&local_hits).await?;
        report.local_extracted += local_hits.len() as u32;
    }

    if still_missing.is_empty() {
        info!(
            instance_id,
            local_extracted = report.local_extracted,
            "Completed local-only CAS icon backfill"
        );
        return Ok(report);
    }

    let now_ms = unix_timestamp_ms() as i64;
    let mut mcim_degraded = false;
    let mut mr_hash_ok = true;
    let mut cf_fp_ok = true;

    // STAGE 2A: Reverse SHA-1 (Modrinth) & Murmur2 (CurseForge) provenance discovery
    let unattributed_sha1s: Vec<String> = still_missing
        .iter()
        .filter(|r| {
            r.upstream_project_id
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
                && r.sha1.len() == 40
        })
        .map(|r| r.sha1.to_ascii_lowercase())
        .collect();

    if !unattributed_sha1s.is_empty() {
        match tokio::time::timeout(
            CF_BATCH_BUDGET,
            mr_default.lookup_versions_by_sha1(&unattributed_sha1s),
        )
        .await
        {
            Ok(Ok(by_sha1)) => {
                for row in &mut still_missing {
                    if row
                        .upstream_project_id
                        .as_deref()
                        .map(str::trim)
                        .unwrap_or("")
                        .is_empty()
                        && let Some(ver) = by_sha1.get(&row.sha1.to_ascii_lowercase())
                    {
                        let _ = db
                            .enrich_cas_blob_provenance_and_pin(
                                &row.sha256,
                                Some("modrinth"),
                                Some(&ver.project_id),
                                Some(&ver.version_id),
                                &[],
                                None,
                                now_ms,
                            )
                            .await;
                        row.upstream_source = Some("modrinth".to_string());
                        row.upstream_project_id = Some(ver.project_id.clone());
                    }
                }
            }
            _ => {
                mr_hash_ok = false;
                mcim_degraded = true;
            }
        }
    }

    let unattributed_fps: Vec<u32> = still_missing
        .iter()
        .filter(|r| {
            r.upstream_project_id
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
        })
        .filter_map(|r| r.murmur2_fingerprint.and_then(|v| u32::try_from(v).ok()))
        .filter(|&fp| fp > 0)
        .collect();

    if !unattributed_fps.is_empty() {
        match tokio::time::timeout(CF_BATCH_BUDGET, cf.lookup_fingerprints(&unattributed_fps)).await
        {
            Ok(Ok(matches)) => {
                let mut by_fp: HashMap<u32, (u64, u64)> = HashMap::new();
                for detail in matches {
                    if let Some(fp) = detail.murmur2 {
                        by_fp.insert(fp, (detail.mod_id, detail.id));
                    }
                }
                for row in &mut still_missing {
                    if row
                        .upstream_project_id
                        .as_deref()
                        .map(str::trim)
                        .unwrap_or("")
                        .is_empty()
                        && let Some(fp) =
                            row.murmur2_fingerprint.and_then(|v| u32::try_from(v).ok())
                        && let Some(&(mod_id, file_id)) = by_fp.get(&fp)
                    {
                        let pid = mod_id.to_string();
                        let fid = file_id.to_string();
                        let _ = db
                            .enrich_cas_blob_provenance_and_pin(
                                &row.sha256,
                                Some("curseforge"),
                                Some(&pid),
                                Some(&fid),
                                &[],
                                None,
                                now_ms,
                            )
                            .await;
                        row.upstream_source = Some("curseforge".to_string());
                        row.upstream_project_id = Some(pid);
                    }
                }
            }
            _ => {
                cf_fp_ok = false;
                if !has_cf_key {
                    mcim_degraded = true;
                }
            }
        }
    }

    // STAGE 3A: Collect CurseForge numeric IDs, Modrinth IDs, AND Stage 2B-1 MCMOD dictionary slugs
    let mut cf_id_set: HashSet<u64> = HashSet::new();
    let mut mr_id_set: HashSet<String> = HashSet::new();
    for row in &still_missing {
        let Some(pid) = row
            .upstream_project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if row.upstream_source.as_deref() == Some("modrinth")
            || (row.upstream_source.as_deref() != Some("curseforge") && pid.parse::<u64>().is_err())
        {
            mr_id_set.insert(pid.to_string());
        } else if let Ok(num) = pid.parse::<u64>() {
            cf_id_set.insert(num);
        }
    }
    let dict_hints = collect_mcmod_dict_hints(&still_missing, &mut mr_id_set);

    let cf_ids: Vec<u64> = cf_id_set.into_iter().collect();
    let mut cf_icons: HashMap<u64, Option<String>> = HashMap::new();
    let mut cf_batch_ok = true;
    if !cf_ids.is_empty() {
        match tokio::time::timeout(CF_BATCH_BUDGET, cf.get_mods_batch(&cf_ids)).await {
            Ok(Ok(details)) => {
                for d in details {
                    cf_icons.insert(d.id, d.icon_url);
                }
            }
            _ => {
                cf_batch_ok = false;
                if !has_cf_key {
                    mcim_degraded = true;
                }
                debug!("CurseForge batch icon lookup failed; engaging Modrinth SHA-1 cross-rescue");
            }
        }
    }

    let mr_fast = if mcim_degraded { mr_direct } else { mr_default };

    // STAGE 3B: Cross-Platform Modrinth SHA-1 Icon Rescue for any unresolved CurseForge blobs
    let mut cross_sha1_to_mr_pid: HashMap<String, String> = HashMap::new();
    let cross_sha1s: Vec<String> = still_missing
        .iter()
        .filter(|row| {
            if row.sha1.len() != 40 {
                return false;
            }
            let Some(pid) = row.upstream_project_id.as_deref().map(str::trim) else {
                return false;
            };
            if let Ok(num) = pid.parse::<u64>() {
                !matches!(cf_icons.get(&num), Some(Some(_)))
            } else {
                false
            }
        })
        .map(|row| row.sha1.to_ascii_lowercase())
        .collect();

    if !cross_sha1s.is_empty() {
        match mr_fast.lookup_versions_by_sha1(&cross_sha1s).await {
            Ok(ver_map) => {
                for (sha1_hex, ver) in ver_map {
                    mr_id_set.insert(ver.project_id.clone());
                    cross_sha1_to_mr_pid.insert(sha1_hex, ver.project_id);
                }
            }
            Err(err) => {
                debug!(error = %err, "Modrinth cross-platform SHA-1 icon rescue skipped");
            }
        }
    }

    let mr_ids: Vec<String> = mr_id_set.into_iter().collect();
    let mut mr_icons: HashMap<String, Option<String>> = HashMap::new();
    let mut mr_batch_ok = true;
    if !mr_ids.is_empty() {
        match mr_fast.get_project_icons_batch(&mr_ids).await {
            Ok(map) => mr_icons = map,
            Err(err) => {
                mr_batch_ok = false;
                debug!(error = %err, "Modrinth get_project_icons_batch failed during icon backfill");
            }
        }
    }

    // Resolve primary + dict-slug + cross-SHA-1 URLs; gather remaining unattributed items for Stage 2B-2 search
    let mut resolved_urls: HashMap<String, String> = HashMap::new();
    let mut search_candidates: Vec<CasBlobRow> = Vec::new();
    for row in &still_missing {
        let mut url_opt: Option<String> = None;

        if let Some(pid) = row
            .upstream_project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let is_cf = row.upstream_source.as_deref() == Some("curseforge")
                || (row.upstream_source.as_deref() != Some("modrinth")
                    && pid.parse::<u64>().is_ok());
            if is_cf {
                if let Ok(num) = pid.parse::<u64>()
                    && let Some(Some(u)) = cf_icons.get(&num)
                {
                    url_opt = Some(u.clone());
                }
            } else if let Some(Some(u)) = mr_icons
                .get(pid)
                .or_else(|| mr_icons.get(&pid.to_ascii_lowercase()))
            {
                url_opt = Some(u.clone());
            }
        }

        // Check Stage 2B-1 MCMOD dictionary Modrinth slug batch result
        if url_opt.is_none()
            && let Some(hint) = dict_hints.get(&row.sha256)
            && let Some(ref slug) = hint.modrinth_slug
            && let Some(Some(u)) = mr_icons.get(slug)
        {
            url_opt = Some(u.clone());
        }

        // Check Stage 3B Modrinth cross-platform SHA-1 rescue
        if url_opt.is_none()
            && let Some(mr_pid) = cross_sha1_to_mr_pid.get(&row.sha1.to_ascii_lowercase())
            && let Some(Some(u)) = mr_icons
                .get(mr_pid)
                .or_else(|| mr_icons.get(&mr_pid.to_ascii_lowercase()))
        {
            url_opt = Some(u.clone());
        }

        if let Some(u) = url_opt {
            resolved_urls.insert(row.sha256.clone(), u);
        } else if row
            .upstream_project_id
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            search_candidates.push(row.clone());
        }
    }

    // STAGE 2B-2: Strict name/slug search icon rescue for patched/translated overrides & shaders
    let (search_hits, search_ok) =
        search_fallback_icon_urls(mr_fast, cf, &search_candidates, &dict_hints).await;
    for (sha256, url) in search_hits {
        resolved_urls.entry(sha256).or_insert(url);
    }

    // Group blobs by resolved `icon_url` so duplicate project icons only download once
    let mut url_to_sha256s: HashMap<String, Vec<String>> = HashMap::new();
    let mut unresolved_blobs: Vec<CasBlobRow> = Vec::new();
    for row in still_missing {
        if let Some(url) = resolved_urls.remove(&row.sha256) {
            url_to_sha256s.entry(url).or_default().push(row.sha256);
        } else {
            unresolved_blobs.push(row);
        }
    }

    // STAGE 4A: Check local `catalog_icons_v1` SSD cache first (0 network bytes if user browsed
    // Download stage!), then streaming 20-way `700ms` hedged parallel download -> single batch SQLite commit.
    let pref = net.mirror_preference();
    let store_dir_dl = paths.store_dir.clone();
    let remote_failed_acc = AtomicU32::new(0);
    let remote_batch_pairs: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    let allow_local_catalog_cache = test_icon_override.is_none();

    stream::iter(url_to_sha256s)
        .for_each_concurrent(ICON_DOWNLOAD_CONCURRENCY, |(icon_url, sha256s)| {
            let cands =
                build_adaptive_icon_candidates(&icon_url, pref, mcim_degraded, test_icon_override);
            let store = store_dir_dl.clone();
            let failed_ref = &remote_failed_acc;
            let pairs_ref = &remote_batch_pairs;
            async move {
                let local_cached_sha1 = if allow_local_catalog_cache {
                    let store_for_local = store.clone();
                    let url_for_local = icon_url.clone();
                    tokio::task::spawn_blocking(move || {
                        try_store_from_local_catalog_icon_cache(&store_for_local, &url_for_local)
                    })
                    .await
                    .ok()
                    .flatten()
                } else {
                    None
                };

                let stored_sha1 = if let Some(sha1) = local_cached_sha1 {
                    Some(sha1)
                } else {
                    let bytes_opt = net
                        .fetch_bounded_bytes_from_candidates(
                            &cands,
                            MAX_REMOTE_ICON_BYTES,
                            ICON_FETCH_TIMEOUT,
                        )
                        .await
                        .ok();
                    if let Some(bytes) = bytes_opt {
                        tokio::task::spawn_blocking(move || store_icon_png(&store, &bytes))
                            .await
                            .ok()
                            .flatten()
                    } else {
                        None
                    }
                };

                if let Some(icon_sha1) = stored_sha1 {
                    let mut guard = pairs_ref.lock();
                    for sha256 in sha256s {
                        guard.push((sha256, icon_sha1.clone()));
                    }
                } else {
                    failed_ref.fetch_add(sha256s.len() as u32, Ordering::Relaxed);
                }
            }
        })
        .await;

    let remote_pairs = remote_batch_pairs.into_inner();
    if !remote_pairs.is_empty() {
        db.set_cas_blob_icons_batch(&remote_pairs).await?;
        report.remote_fetched = remote_pairs.len() as u32;
    }
    report.remaining_missing += remote_failed_acc.load(Ordering::Relaxed);

    // STAGE 4B: ONLY when all network queries ran cleanly, extract representative `1:1` square
    // pixel sprites from inside private/unpublished custom mod JARs, and only mark `"none"`
    // when zero online AND zero in-JAR sprite exists (preventing false tombstones during GFW/522!).
    let all_remote_healthy = mr_hash_ok && cf_fp_ok && cf_batch_ok && mr_batch_ok && search_ok;
    if !unresolved_blobs.is_empty() {
        if all_remote_healthy {
            let sprite_hits = extract_post_remote_representative_sprites(
                paths.store_dir.clone(),
                unresolved_blobs.clone(),
            )
            .await?;
            let mut sprite_set = HashSet::with_capacity(sprite_hits.len());
            let mut stage4b_batch = Vec::with_capacity(unresolved_blobs.len());
            for (sha256, icon_sha1) in sprite_hits {
                sprite_set.insert(sha256.clone());
                stage4b_batch.push((sha256, icon_sha1));
                report.local_extracted += 1;
            }
            for row in unresolved_blobs {
                if !sprite_set.contains(&row.sha256) {
                    stage4b_batch.push((row.sha256, "none".to_string()));
                    report.marked_no_icon += 1;
                }
            }
            if !stage4b_batch.is_empty() {
                let _ = db.set_cas_blob_icons_batch(&stage4b_batch).await;
            }
        } else {
            // Network was degraded/captive-portal/offline: NEVER poison SQLite with `"none"`!
            report.remaining_missing += unresolved_blobs.len() as u32;
        }
    }

    info!(
        instance_id,
        local_extracted = report.local_extracted,
        remote_fetched = report.remote_fetched,
        marked_no_icon = report.marked_no_icon,
        remaining_missing = report.remaining_missing,
        mcim_degraded,
        all_remote_healthy,
        "Completed 5-stage CAS icon backfill"
    );
    Ok(report)
}
