mod forge_neoforge;
mod optifine;

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

use core_net::{MirrorPreference, NetClient};
use core_types::AppResult;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::catalog_disk_cache::{
    CATALOG_CACHE_TTL as DISK_CATALOG_TTL, read_disk_catalog_snapshot, try_claim_bg_refresh,
    write_disk_catalog_snapshot,
};
use crate::component::LoaderKind;
use crate::loaders::liteloader::builtin_liteloader_versions_for_mc;

pub use self::forge_neoforge::neoforge_version_to_mc_version;
use self::forge_neoforge::{fetch_forge_versions, fetch_neoforge_versions};
use self::optifine::fetch_optifine_versions;

pub(super) const CATALOG_CACHE_TTL: Duration = DISK_CATALOG_TTL;
const MAX_LOADER_CACHE_ENTRIES: usize = 64;

type LoaderCacheMap =
    HashMap<(String, LoaderKind, MirrorPreference), (Instant, Vec<LoaderVersionSummary>)>;

fn loader_catalog_cache() -> &'static RwLock<LoaderCacheMap> {
    static CACHE: OnceLock<RwLock<LoaderCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn loader_disk_snapshot_filename(
    mc_version: &str,
    loader: LoaderKind,
    pref: MirrorPreference,
) -> String {
    let clean_mc: String = mc_version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let loader_tag = format!("{loader:?}").to_ascii_lowercase();
    let pref_tag = match pref {
        MirrorPreference::SmartDomestic => "dom",
        MirrorPreference::OfficialFirst => "off1",
        MirrorPreference::OfficialOnly => "offonly",
    };
    format!("loader_{clean_mc}_{loader_tag}_{pref_tag}.json")
}

fn get_cached_loader_list(
    mc_version: &str,
    loader: LoaderKind,
    pref: MirrorPreference,
) -> Option<Vec<LoaderVersionSummary>> {
    let guard = loader_catalog_cache().read().ok()?;
    let (ts, data) = guard.get(&(mc_version.to_string(), loader, pref))?;
    if ts.elapsed() < CATALOG_CACHE_TTL {
        Some(data.clone())
    } else {
        None
    }
}

fn put_cached_loader_list_at(
    mc_version: &str,
    loader: LoaderKind,
    pref: MirrorPreference,
    list: &[LoaderVersionSummary],
    ts: Instant,
) {
    if let Ok(mut guard) = loader_catalog_cache().write() {
        let key = (mc_version.to_string(), loader, pref);
        if !guard.contains_key(&key) && guard.len() >= MAX_LOADER_CACHE_ENTRIES {
            guard.retain(|_, (t, _)| t.elapsed() < CATALOG_CACHE_TTL);
            while guard.len() >= MAX_LOADER_CACHE_ENTRIES {
                let Some(oldest) = guard
                    .iter()
                    .min_by_key(|(_, (t, _))| *t)
                    .map(|(k, _)| k.clone())
                else {
                    break;
                };
                guard.remove(&oldest);
            }
        }
        guard.insert(key, (ts, list.to_vec()));
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LoaderVersionSummary {
    pub version: String,
    pub mc_version: String,
    pub loader: LoaderKind,
    pub recommended: bool,
    pub release_time: Option<String>,
    pub branch: Option<String>,
    pub of_type: Option<String>,
    pub of_patch: Option<String>,
}

/// Fetches available versions for any supported mod loader matching `mc_version`,
/// using 5-minute in-memory caching (keyed by `MirrorPreference`) + hedged multi-source racing
/// (BMCLAPI / ForgeCDN / Official) while respecting the 5 non-rewrite blacklists.
pub async fn fetch_loader_versions(
    net: &NetClient,
    mc_version: &str,
    loader: LoaderKind,
) -> AppResult<Vec<LoaderVersionSummary>> {
    if loader == LoaderKind::Vanilla {
        return Ok(Vec::new());
    }
    if loader == LoaderKind::LiteLoader {
        return Ok(builtin_liteloader_versions_for_mc(mc_version));
    }

    let pref = net.mirror_preference();
    if let Some(cached) = get_cached_loader_list(mc_version, loader, pref) {
        return Ok(cached);
    }

    let snap_file = loader_disk_snapshot_filename(mc_version, loader, pref);
    if let Some((disk_list, is_stale)) =
        read_disk_catalog_snapshot::<Vec<LoaderVersionSummary>>(&snap_file).await
    {
        let seed_ts = if is_stale {
            Instant::now()
                .checked_sub(CATALOG_CACHE_TTL.saturating_sub(Duration::from_secs(60)))
                .unwrap_or_else(Instant::now)
        } else {
            Instant::now()
        };
        put_cached_loader_list_at(mc_version, loader, pref, &disk_list, seed_ts);
        if is_stale && let Some(_bg_guard) = try_claim_bg_refresh(&snap_file) {
            let net_bg = net.clone();
            let mc_bg = mc_version.to_string();
            let file_bg = snap_file.clone();
            tokio::spawn(async move {
                let _hold = _bg_guard;
                let _ =
                    fetch_and_persist_loader_versions(&net_bg, &mc_bg, loader, pref, file_bg).await;
            });
        }
        return Ok(disk_list);
    }

    fetch_and_persist_loader_versions(net, mc_version, loader, pref, snap_file).await
}

async fn fetch_and_persist_loader_versions(
    net: &NetClient,
    mc_version: &str,
    loader: LoaderKind,
    pref: MirrorPreference,
    snap_file: String,
) -> AppResult<Vec<LoaderVersionSummary>> {
    let list = match loader {
        LoaderKind::Fabric => fetch_fabric_versions(net, mc_version).await?,
        LoaderKind::Quilt => fetch_quilt_versions(net, mc_version).await?,
        LoaderKind::Forge => fetch_forge_versions(net, mc_version).await?,
        LoaderKind::NeoForge => fetch_neoforge_versions(net, mc_version).await?,
        LoaderKind::OptiFine => fetch_optifine_versions(net, mc_version).await?,
        LoaderKind::Vanilla | LoaderKind::LiteLoader => unreachable!(),
    };

    if !list.is_empty() {
        put_cached_loader_list_at(mc_version, loader, pref, &list, Instant::now());
        write_disk_catalog_snapshot(snap_file, list.clone()).await;
    }
    Ok(list)
}

#[derive(Debug, Deserialize)]
struct FabricLoaderListItem {
    loader: FabricLoaderMeta,
}

#[derive(Debug, Deserialize)]
struct FabricLoaderMeta {
    version: String,
    #[serde(default)]
    stable: bool,
}

async fn fetch_fabric_versions(
    net: &NetClient,
    mc_version: &str,
) -> AppResult<Vec<LoaderVersionSummary>> {
    let url = format!("https://meta.fabricmc.net/v2/versions/loader/{mc_version}");
    let items: Vec<FabricLoaderListItem> = net.fetch_json(&url).await?;
    let mut marked_recommended = false;
    Ok(items
        .into_iter()
        .map(|it| {
            let rec = it.loader.stable && !marked_recommended;
            if rec {
                marked_recommended = true;
            }
            LoaderVersionSummary {
                version: it.loader.version,
                mc_version: mc_version.to_string(),
                loader: LoaderKind::Fabric,
                recommended: rec,
                release_time: None,
                branch: None,
                of_type: None,
                of_patch: None,
            }
        })
        .collect())
}

async fn fetch_quilt_versions(
    net: &NetClient,
    mc_version: &str,
) -> AppResult<Vec<LoaderVersionSummary>> {
    // Blacklist #2: Quilt Meta stays direct official (never rewritten to BMCLAPI)
    let url = format!("https://meta.quiltmc.org/v3/versions/loader/{mc_version}");
    let items: Vec<FabricLoaderListItem> = net.fetch_json(&url).await?;
    let mut marked_recommended = false;
    Ok(items
        .into_iter()
        .map(|it| {
            let is_beta = it.loader.version.contains("beta");
            let rec = !is_beta && !marked_recommended;
            if rec {
                marked_recommended = true;
            }
            LoaderVersionSummary {
                version: it.loader.version,
                mc_version: mc_version.to_string(),
                loader: LoaderKind::Quilt,
                recommended: rec,
                release_time: None,
                branch: None,
                of_type: None,
                of_patch: None,
            }
        })
        .collect())
}
