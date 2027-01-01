use std::collections::HashMap;
use std::hash::Hash;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use core_net::NetClient;
use core_types::{AppError, AppResult};
use parking_lot::Mutex;

use crate::curseforge::{CfModDetail, CurseForgeClient, cf_file_detail_to_version_dto};
use crate::models::{PlatformProjectSummaryDto, PlatformSource, PlatformVersionDto};
use crate::modrinth::ModrinthClient;

use super::dependency_graph::quilt_replacement_project_id;

const META_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_CACHED_PROJECTS: usize = 512;
const MAX_CACHED_VERSION_LISTS: usize = 256;
const MAX_CACHED_SINGLE_VERSIONS: usize = 512;

struct TtlEntry<V> {
    value: V,
    inserted_at: Instant,
    last_hit_at: Instant,
}

struct BoundedTtlMap<K, V> {
    cap: usize,
    map: HashMap<K, TtlEntry<V>>,
}

impl<K: Eq + Hash + Clone, V: Clone> BoundedTtlMap<K, V> {
    fn new(cap: usize) -> Self {
        Self {
            cap,
            map: HashMap::with_capacity(cap.min(64)),
        }
    }

    fn get(&mut self, key: &K) -> Option<V> {
        let now = Instant::now();
        let expired = self
            .map
            .get(key)
            .is_some_and(|e| now.saturating_duration_since(e.inserted_at) > META_CACHE_TTL);
        if expired {
            self.map.remove(key);
            return None;
        }
        let entry = self.map.get_mut(key)?;
        entry.last_hit_at = now;
        Some(entry.value.clone())
    }

    fn insert(&mut self, key: K, value: V) {
        let now = Instant::now();
        if !self.map.contains_key(&key) && self.map.len() >= self.cap {
            self.map
                .retain(|_, e| now.saturating_duration_since(e.inserted_at) <= META_CACHE_TTL);
            while self.map.len() >= self.cap {
                let Some(oldest_key) = self
                    .map
                    .iter()
                    .min_by_key(|(_, e)| e.last_hit_at)
                    .map(|(k, _)| k.clone())
                else {
                    break;
                };
                self.map.remove(&oldest_key);
            }
        }
        self.map.insert(
            key,
            TtlEntry {
                value,
                inserted_at: now,
                last_hit_at: now,
            },
        );
    }
}

type VersionListKey = (String, PlatformSource, String, String, String);
type SingleVersionKey = (String, PlatformSource, String);

struct PlatformMetaCache {
    mr_projects: Mutex<BoundedTtlMap<(String, String), PlatformProjectSummaryDto>>,
    cf_mods: Mutex<BoundedTtlMap<(String, u64), CfModDetail>>,
    version_lists: Mutex<BoundedTtlMap<VersionListKey, Vec<PlatformVersionDto>>>,
    single_versions: Mutex<BoundedTtlMap<SingleVersionKey, PlatformVersionDto>>,
}

impl PlatformMetaCache {
    fn global() -> &'static Self {
        static CACHE: OnceLock<PlatformMetaCache> = OnceLock::new();
        CACHE.get_or_init(|| Self {
            mr_projects: Mutex::new(BoundedTtlMap::new(MAX_CACHED_PROJECTS)),
            cf_mods: Mutex::new(BoundedTtlMap::new(MAX_CACHED_PROJECTS)),
            version_lists: Mutex::new(BoundedTtlMap::new(MAX_CACHED_VERSION_LISTS)),
            single_versions: Mutex::new(BoundedTtlMap::new(MAX_CACHED_SINGLE_VERSIONS)),
        })
    }
}

fn loaders_cache_key(loaders: &[String]) -> String {
    if loaders.is_empty() {
        return String::new();
    }
    let mut norm: Vec<String> = loaders
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    norm.sort();
    norm.dedup();
    norm.join(",")
}

pub(super) async fn get_mr_project_cached(
    mr: &ModrinthClient<'_>,
    id_or_slug: &str,
) -> AppResult<PlatformProjectSummaryDto> {
    let scope = mr.cache_scope();
    let key = (scope.clone(), id_or_slug.trim().to_ascii_lowercase());
    if let Some(hit) = PlatformMetaCache::global().mr_projects.lock().get(&key) {
        return Ok(hit);
    }
    let proj = mr.get_project(id_or_slug).await?;
    {
        let mut guard = PlatformMetaCache::global().mr_projects.lock();
        guard.insert(key, proj.clone());
        let id_key = (scope.clone(), proj.project_id.to_ascii_lowercase());
        guard.insert(id_key, proj.clone());
        if !proj.slug.is_empty() {
            let slug_key = (scope, proj.slug.to_ascii_lowercase());
            guard.insert(slug_key, proj.clone());
        }
    }
    Ok(proj)
}

pub(super) async fn get_mr_version_cached(
    mr: &ModrinthClient<'_>,
    version_id: &str,
) -> AppResult<PlatformVersionDto> {
    let scope = mr.cache_scope();
    let key = (
        scope,
        PlatformSource::Modrinth,
        version_id.trim().to_ascii_lowercase(),
    );
    if let Some(hit) = PlatformMetaCache::global().single_versions.lock().get(&key) {
        return Ok(hit);
    }
    let ver = mr.get_version(version_id).await?;
    PlatformMetaCache::global()
        .single_versions
        .lock()
        .insert(key, ver.clone());
    Ok(ver)
}

pub(super) async fn get_mr_project_versions_cached(
    mr: &ModrinthClient<'_>,
    id_or_slug: &str,
    mc_version: Option<&str>,
    loaders: &[String],
) -> AppResult<Vec<PlatformVersionDto>> {
    let scope = mr.cache_scope();
    let mc_key = mc_version.map(str::trim).unwrap_or("").to_string();
    let loader_key = loaders_cache_key(loaders);
    let key = (
        scope.clone(),
        PlatformSource::Modrinth,
        id_or_slug.trim().to_ascii_lowercase(),
        mc_key.clone(),
        loader_key.clone(),
    );
    if let Some(hit) = PlatformMetaCache::global().version_lists.lock().get(&key) {
        return Ok(hit);
    }
    let versions = mr
        .get_project_versions(id_or_slug, mc_version, loaders)
        .await?;
    {
        let cache = PlatformMetaCache::global();
        let mut vl = cache.version_lists.lock();
        vl.insert(key, versions.clone());
        if let Some(first) = versions.first()
            && !first.project_id.is_empty()
        {
            let canon_key = (
                scope.clone(),
                PlatformSource::Modrinth,
                first.project_id.to_ascii_lowercase(),
                mc_key,
                loader_key,
            );
            vl.insert(canon_key, versions.clone());
        }
        drop(vl);
        let mut sv = cache.single_versions.lock();
        for v in versions.iter().take(12) {
            sv.insert(
                (
                    scope.clone(),
                    PlatformSource::Modrinth,
                    v.version_id.to_ascii_lowercase(),
                ),
                v.clone(),
            );
        }
    }
    Ok(versions)
}

pub(super) async fn get_cf_mod_cached(
    cf: &CurseForgeClient<'_>,
    mod_id: u64,
) -> AppResult<CfModDetail> {
    let scope = cf.cache_scope();
    let key = (scope, mod_id);
    if let Some(hit) = PlatformMetaCache::global().cf_mods.lock().get(&key) {
        return Ok(hit);
    }
    let detail = cf.get_mod(mod_id).await?;
    PlatformMetaCache::global()
        .cf_mods
        .lock()
        .insert(key, detail.clone());
    Ok(detail)
}

pub(super) async fn get_cf_file_version_cached(
    cf: &CurseForgeClient<'_>,
    mod_id: u64,
    file_id: u64,
) -> AppResult<PlatformVersionDto> {
    let scope = cf.cache_scope();
    let key = (
        scope,
        PlatformSource::CurseForge,
        format!("{mod_id}:{file_id}"),
    );
    if let Some(hit) = PlatformMetaCache::global().single_versions.lock().get(&key) {
        return Ok(hit);
    }
    let f = cf.get_file(mod_id, file_id).await?;
    if f.mod_id != 0 && f.mod_id != mod_id {
        return Err(AppError::Validation(format!(
            "CurseForge 文件 #{file_id} 不属于项目 #{mod_id}（实际属于 #{}）",
            f.mod_id
        )));
    }
    let dto = cf_file_detail_to_version_dto(f);
    PlatformMetaCache::global()
        .single_versions
        .lock()
        .insert(key, dto.clone());
    Ok(dto)
}

pub(super) async fn get_cf_mod_files_cached(
    cf: &CurseForgeClient<'_>,
    mod_id: u64,
    mc_version: Option<&str>,
    loaders: &[String],
) -> AppResult<Vec<PlatformVersionDto>> {
    let scope = cf.cache_scope();
    let mc_key = mc_version.map(str::trim).unwrap_or("").to_string();
    let loader_key = loaders_cache_key(loaders);
    let key = (
        scope.clone(),
        PlatformSource::CurseForge,
        mod_id.to_string(),
        mc_key,
        loader_key,
    );
    if let Some(hit) = PlatformMetaCache::global().version_lists.lock().get(&key) {
        return Ok(hit);
    }
    let versions = cf.get_mod_files(mod_id, mc_version, loaders).await?;
    {
        let cache = PlatformMetaCache::global();
        cache.version_lists.lock().insert(key, versions.clone());
        let mut sv = cache.single_versions.lock();
        for v in versions.iter().take(12) {
            if let Ok(fid) = v.version_id.parse::<u64>() {
                sv.insert(
                    (
                        scope.clone(),
                        PlatformSource::CurseForge,
                        format!("{mod_id}:{fid}"),
                    ),
                    v.clone(),
                );
            }
        }
    }
    Ok(versions)
}

/// Public cached version-list fetcher shared by `get_platform_project_versions_cmd` and
/// `inspect_project_for_instance` so clicking a project row and then clicking "Install"
/// incurs zero duplicate upstream HTTP requests within the 5-minute TTL window.
pub async fn fetch_project_versions_cached(
    net: &NetClient,
    curseforge_api_key: Option<String>,
    platform: PlatformSource,
    project_id: &str,
    mc_version: Option<&str>,
    loaders: &[String],
) -> AppResult<Vec<PlatformVersionDto>> {
    match platform {
        PlatformSource::Modrinth => {
            let mr = ModrinthClient::new(net);
            get_mr_project_versions_cached(&mr, project_id, mc_version, loaders).await
        }
        PlatformSource::CurseForge => {
            let numeric_id: u64 = project_id.trim().parse().map_err(|_| {
                AppError::Validation(format!("无效的 CurseForge 项目 ID: {project_id}"))
            })?;
            let cf = CurseForgeClient::new(net, curseforge_api_key);
            get_cf_mod_files_cached(&cf, numeric_id, mc_version, loaders).await
        }
    }
}

/// Best-effort concurrent prefetcher for a single dependency or batch root node into RAM cache.
#[allow(clippy::too_many_arguments)]
pub(super) async fn warm_node_into_cache(
    mr: &ModrinthClient<'_>,
    cf: &CurseForgeClient<'_>,
    platform: PlatformSource,
    raw_project_id: &str,
    pinned_version_id: Option<&str>,
    mc_version: &str,
    loaders: &[String],
    is_quilt: bool,
    is_root: bool,
) {
    let mut target_pid = raw_project_id;
    let mut target_vid = pinned_version_id;
    if !is_root
        && is_quilt
        && let Some(alt) = quilt_replacement_project_id(platform, raw_project_id)
    {
        target_pid = alt;
        target_vid = None;
    }

    match platform {
        PlatformSource::Modrinth => {
            if let Some(vid) = target_vid {
                let _ = tokio::join!(
                    get_mr_project_cached(mr, target_pid),
                    get_mr_version_cached(mr, vid),
                );
            } else {
                let _ = tokio::join!(
                    get_mr_project_cached(mr, target_pid),
                    get_mr_project_versions_cached(mr, target_pid, Some(mc_version), loaders),
                );
            }
        }
        PlatformSource::CurseForge => {
            let Ok(num_id) = target_pid.parse::<u64>() else {
                return;
            };
            if let Some(vid) = target_vid
                && let Ok(fid) = vid.parse::<u64>()
            {
                let _ = tokio::join!(
                    get_cf_mod_cached(cf, num_id),
                    get_cf_file_version_cached(cf, num_id, fid),
                );
            } else {
                let _ = tokio::join!(
                    get_cf_mod_cached(cf, num_id),
                    get_cf_mod_files_cached(cf, num_id, Some(mc_version), loaders),
                );
            }
        }
    }
}
