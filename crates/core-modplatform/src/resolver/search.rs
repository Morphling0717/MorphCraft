use core_db::Database;
use core_net::NetClient;
use core_types::AppResult;

use crate::curseforge::CurseForgeClient;
use crate::mcim_translate::{fetch_mcim_zh_summaries, peek_cached_mcim_zh_summaries};
use crate::mcmod_dict::{McmodDictionary, extract_ascii_query_tokens};
use crate::models::{PlatformSearchReq, PlatformSearchResultDto, PlatformSource, ResourceKind};
use crate::modrinth::ModrinthClient;

use super::dependency_graph::compatible_loaders_for_instance;
use super::installed_index::InstalledIndex;

/// Unified 4-in-1 Chinese resource search across Modrinth / CurseForge + MCMOD dictionary +
/// MCIM AI batch Chinese description translation + target-instance installed state detection.
pub async fn search_platform_resources(
    db: &Database,
    net: &NetClient,
    curseforge_api_key: Option<String>,
    req: &PlatformSearchReq,
) -> AppResult<PlatformSearchResultDto> {
    let (mut res, missing_zh_ids) =
        search_platform_resources_fast(db, net, curseforge_api_key, req).await?;
    if !missing_zh_ids.is_empty() {
        let fetched = fetch_mcim_zh_summaries(net, req.platform, &missing_zh_ids).await;
        for item in &mut res.items {
            if item.zh_summary.is_none()
                && let Some(zh) = fetched.get(&item.project_id)
            {
                item.zh_summary = Some(zh.clone());
            }
        }
    }
    Ok(res)
}

/// Non-blocking fast path for interactive UI searches: returns Modrinth/CurseForge results
/// immediately with `0ms` offline `McmodDictionary` titles/abbrs, already-cached `zh_summary`
/// entries, and live SQLite `InstalledIndex`, plus any `missing_zh_ids` for async background backfill.
pub async fn search_platform_resources_fast(
    db: &Database,
    net: &NetClient,
    curseforge_api_key: Option<String>,
    req: &PlatformSearchReq,
) -> AppResult<(PlatformSearchResultDto, Vec<String>)> {
    let is_modpack = req.kind == ResourceKind::Modpack;
    let dict = McmodDictionary::global();

    let (mc_ver, loaders, installed_index) = if let Some(inst_id) = req
        .target_instance_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(inst) = db.get_instance(inst_id).await? {
            let mc = req
                .mc_version
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| inst.mc_version.clone());
            let ldrs =
                if let Some(explicit) = req.loader.as_deref().filter(|s| !s.trim().is_empty()) {
                    compatible_loaders_for_instance(&mc, explicit)
                } else {
                    compatible_loaders_for_instance(&mc, &inst.primary_loader)
                };
            let installed_idx = if let Some(domain) = req.kind.content_domain() {
                let rows = db
                    .list_instance_files_with_blobs(inst_id, Some(domain.as_dir_name()))
                    .await
                    .unwrap_or_default();
                Some(InstalledIndex::from_rows(&rows, false))
            } else {
                None
            };
            (Some(mc), ldrs, installed_idx)
        } else {
            let ldrs = req
                .loader
                .as_deref()
                .map(|l| {
                    compatible_loaders_for_instance(req.mc_version.as_deref().unwrap_or(""), l)
                })
                .unwrap_or_default();
            (req.mc_version.clone(), ldrs, None)
        }
    } else {
        let ldrs = req
            .loader
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|l| compatible_loaders_for_instance(req.mc_version.as_deref().unwrap_or(""), l))
            .unwrap_or_default();
        (req.mc_version.clone(), ldrs, None)
    };

    let use_mcmod_dict_for_kind = matches!(req.kind, ResourceKind::Mod | ResourceKind::Modpack);
    let translated = if use_mcmod_dict_for_kind {
        dict.translate_search_query(&req.query, is_modpack)
    } else {
        None
    };
    let pack_ascii_fallback = if !use_mcmod_dict_for_kind {
        extract_ascii_query_tokens(&req.query)
    } else {
        None
    };
    let effective_query = translated
        .as_ref()
        .map(|t| t.english_query.as_str())
        .or(pack_ascii_fallback.as_deref())
        .unwrap_or_else(|| req.query.trim());
    let limit = req.limit.clamp(1, 50);

    let (mut items, total_hits) = match req.platform {
        PlatformSource::Modrinth => {
            let mr = ModrinthClient::new(net);
            let (mut hits, total) = mr
                .search(
                    req.kind,
                    effective_query,
                    mc_ver.as_deref(),
                    &loaders,
                    req.sort,
                    req.offset,
                    limit,
                )
                .await?;
            if req.offset == 0
                && let Some(tr) = &translated
                && let Some(top_slug) = tr.modrinth_slugs.first()
            {
                let pos = hits
                    .iter()
                    .position(|h| h.slug.eq_ignore_ascii_case(top_slug))
                    .or_else(|| {
                        let prefix = format!("{top_slug}-");
                        hits.iter().position(|h| {
                            let s = h.slug.to_ascii_lowercase();
                            s == format!("{prefix}fabric")
                                || s == format!("{prefix}forge")
                                || s == format!("{prefix}neoforge")
                        })
                    });
                if let Some(idx) = pos
                    && idx > 0
                {
                    let matched = hits.remove(idx);
                    hits.insert(0, matched);
                }
            }
            (hits, total)
        }
        PlatformSource::CurseForge => {
            let cf = CurseForgeClient::new(net, curseforge_api_key);
            let (mut hits, total) = cf
                .search(
                    req.kind,
                    effective_query,
                    mc_ver.as_deref(),
                    &loaders,
                    req.sort,
                    req.offset,
                    limit,
                )
                .await?;
            if req.offset == 0
                && let Some(tr) = &translated
                && let Some(top_slug) = tr.curseforge_slugs.first()
                && let Some(pos) = hits
                    .iter()
                    .position(|h| h.slug.eq_ignore_ascii_case(top_slug))
                && pos > 0
            {
                let matched = hits.remove(pos);
                hits.insert(0, matched);
            }
            (hits, total)
        }
    };

    let ids: Vec<String> = items.iter().map(|i| i.project_id.clone()).collect();
    let (zh_summaries, missing_zh_ids) = peek_cached_mcim_zh_summaries(req.platform, &ids);

    for item in &mut items {
        if use_mcmod_dict_for_kind
            && let Some(entry) = dict.enrich(is_modpack, req.platform, &item.slug, None)
        {
            item.zh_title = entry.display_zh_title().map(ToString::to_string);
            item.abbr = (!entry.abbr.is_empty()).then(|| entry.abbr.clone());
            item.mcmod_url = Some(entry.mcmod_url());
        }
        if let Some(zh) = zh_summaries.get(&item.project_id) {
            item.zh_summary = Some(zh.clone());
        }
        if let Some(inst_idx) = &installed_index
            && let Some((_, ver)) =
                inst_idx.check_match(req.platform, &item.project_id, &item.slug, None)
        {
            item.installed_in_target = true;
            item.installed_version = Some(ver);
        }
    }

    Ok((
        PlatformSearchResultDto {
            items,
            total_hits,
            offset: req.offset,
            limit,
            translated_query: translated
                .as_ref()
                .map(|t| t.english_query.clone())
                .or(pack_ascii_fallback),
            used_mcmod_dict: translated.is_some(),
        },
        missing_zh_ids,
    ))
}
