use std::collections::HashSet;
use std::time::Duration;

use core_net::{
    BMCLAPI_ROOT, CandidateUrl, MirrorPreference, NetClient, UpstreamPool,
    bmclapi_optifine_mc_version,
};
use core_types::{AppError, AppResult};
use serde::Deserialize;
use tracing::warn;

use crate::component::LoaderKind;

use super::LoaderVersionSummary;

#[derive(Debug, Deserialize)]
struct BmclOptiFineItem {
    #[serde(rename = "type")]
    of_type: String,
    patch: String,
}

async fn fetch_optifine_from_official(
    net: &NetClient,
    mc_version: &str,
    lookup_mc: &str,
) -> AppResult<Vec<LoaderVersionSummary>> {
    let html = net
        .fetch_html_direct("https://optifine.net/downloads", Duration::from_secs(12))
        .await?;
    Ok(parse_official_optifine_downloads_html(
        &html, mc_version, lookup_mc,
    ))
}

async fn fetch_optifine_from_bmclapi(
    net: &NetClient,
    mc_version: &str,
    lookup_mc: &str,
) -> AppResult<Vec<LoaderVersionSummary>> {
    let cands = [CandidateUrl {
        url: format!("{BMCLAPI_ROOT}/optifine/{lookup_mc}"),
        pool: UpstreamPool::Bmclapi,
    }];
    let items: Vec<BmclOptiFineItem> = match net.fetch_json_from_candidates(&cands).await {
        Ok(items) => items,
        Err(err) if err.to_string().contains("HTTP 404") => Vec::new(),
        Err(err) => return Err(err),
    };

    let mut seen = HashSet::new();
    let mut deduped = Vec::new();
    for item in items.into_iter().rev() {
        let key = format!("{mc_version}_{}_{}", item.of_type, item.patch);
        if seen.insert(key.clone()) {
            deduped.push((key, item.of_type, item.patch));
        }
    }

    let mut marked_rec = false;
    Ok(deduped
        .into_iter()
        .map(|(ver, of_type, of_patch)| {
            let lower_p = of_patch.to_ascii_lowercase();
            let is_preview = lower_p.starts_with("pre") || lower_p.starts_with("alpha");
            let rec = !is_preview && !marked_rec;
            if rec {
                marked_rec = true;
            }
            LoaderVersionSummary {
                version: ver,
                mc_version: mc_version.to_string(),
                loader: LoaderKind::OptiFine,
                recommended: rec,
                release_time: None,
                branch: None,
                of_type: Some(of_type),
                of_patch: Some(of_patch),
            }
        })
        .collect())
}

pub(super) async fn fetch_optifine_versions(
    net: &NetClient,
    mc_version: &str,
) -> AppResult<Vec<LoaderVersionSummary>> {
    let lookup_mc = bmclapi_optifine_mc_version(mc_version);
    match net.mirror_preference() {
        MirrorPreference::OfficialOnly => {
            fetch_optifine_from_official(net, mc_version, &lookup_mc).await
        }
        MirrorPreference::OfficialFirst => {
            match fetch_optifine_from_official(net, mc_version, &lookup_mc).await {
                Ok(list) => Ok(list),
                Err(off_err) => {
                    warn!(
                        mc = %mc_version,
                        error = %off_err,
                        "Official optifine.net catalog failed under OfficialFirst; falling back to BMCLAPI"
                    );
                    fetch_optifine_from_bmclapi(net, mc_version, &lookup_mc)
                        .await
                        .map_err(|bmcl_err| {
                            AppError::Internal(format!(
                                "拉取 OptiFine 版本列表失败 (Official: {off_err}; BMCLAPI: {bmcl_err})"
                            ))
                        })
                }
            }
        }
        MirrorPreference::SmartDomestic => {
            match fetch_optifine_from_bmclapi(net, mc_version, &lookup_mc).await {
                Ok(list) => Ok(list),
                Err(bmcl_err) => {
                    warn!(
                        mc = %mc_version,
                        error = %bmcl_err,
                        "BMCLAPI OptiFine catalog failed under SmartDomestic; falling back to optifine.net"
                    );
                    fetch_optifine_from_official(net, mc_version, &lookup_mc)
                        .await
                        .map_err(|off_err| {
                            AppError::Internal(format!(
                                "拉取 OptiFine 版本列表失败 (BMCLAPI: {bmcl_err}; Official: {off_err})"
                            ))
                        })
                }
            }
        }
    }
}

fn parse_official_optifine_downloads_html(
    html: &str,
    mc_version: &str,
    lookup_mc: &str,
) -> Vec<LoaderVersionSummary> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let needle = "adloadx?f=";
    let mut cursor = html;
    while let Some(pos) = cursor.find(needle) {
        cursor = &cursor[pos + needle.len()..];
        let end = cursor
            .find(['\'', '"', '&', '<', '>', ' ', '\r', '\n'])
            .unwrap_or(cursor.len());
        let fname = &cursor[..end];
        let Some(stem) = fname.strip_suffix(".jar") else {
            continue;
        };
        let clean = stem
            .strip_prefix("preview_OptiFine_")
            .or_else(|| stem.strip_prefix("OptiFine_"));
        let Some(rest) = clean else {
            continue;
        };
        let Some(after_mc) = rest.strip_prefix(&format!("{lookup_mc}_")) else {
            continue;
        };
        let (of_type, of_patch) = if let Some(p) = after_mc.strip_prefix("HD_U_") {
            ("HD_U".to_string(), p.to_string())
        } else if let Some((t, p)) = after_mc.rsplit_once('_') {
            (t.to_string(), p.to_string())
        } else {
            continue;
        };
        let ver = format!("{mc_version}_{of_type}_{of_patch}");
        if seen.insert(ver.clone()) {
            found.push((ver, of_type, of_patch));
        }
    }
    let mut marked_rec = false;
    found
        .into_iter()
        .map(|(ver, of_type, of_patch)| {
            let lower_p = of_patch.to_ascii_lowercase();
            let is_preview = lower_p.starts_with("pre") || lower_p.starts_with("alpha");
            let rec = !is_preview && !marked_rec;
            if rec {
                marked_rec = true;
            }
            LoaderVersionSummary {
                version: ver,
                mc_version: mc_version.to_string(),
                loader: LoaderKind::OptiFine,
                recommended: rec,
                release_time: None,
                branch: None,
                of_type: Some(of_type),
                of_patch: Some(of_patch),
            }
        })
        .collect()
}
