use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

use core_db::Database;
pub use core_modplatform::canonical_catalog_icon_hash;
use core_modplatform::{
    InstalledIndex, PlatformSearchReq, PlatformSearchResultDto, PlatformSource,
    compatible_loaders_for_instance, peek_cached_mcim_zh_summaries,
};
use core_net::{NetClient, build_icon_download_candidates, read_bounded_bytes};
use core_storage::detect_raster_icon_mime;
use core_types::{ResolvedAppPaths, SafeJsUint, unix_timestamp_ms};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;
use tauri::{AppHandle, Emitter};
use tokio::sync::Semaphore;

const SEARCH_CACHE_DIR_NAME: &str = "catalog_search_v1";
const ICON_CACHE_DIR_NAME: &str = "catalog_icons_v1";
const MCIM_TRANSLATIONS_FILE_NAME: &str = "mcim_zh_summaries_v1.json";

const MAX_RAM_SEARCH_PAGES: usize = 32;
const MAX_CACHED_SEARCH_PAGES: usize = 160;
const MAX_CACHED_CATALOG_ICONS: usize = 1200;
const MAX_CATALOG_ICON_BYTES: usize = 256 * 1024;
const ICON_CANDIDATE_TIMEOUT: Duration = Duration::from_millis(1400);

static SEARCH_WRITE_COUNTER: AtomicUsize = AtomicUsize::new(0);
static ICON_BATCH_COUNTER: AtomicUsize = AtomicUsize::new(0);
static RAM_SEARCH_TICK: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
struct RamSearchEntry {
    saved_at_ms: u64,
    result: PlatformSearchResultDto,
    last_hit_tick: u64,
}

fn search_ram_lru() -> &'static Mutex<HashMap<String, RamSearchEntry>> {
    static MAP: OnceLock<Mutex<HashMap<String, RamSearchEntry>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::with_capacity(MAX_RAM_SEARCH_PAGES)))
}

fn put_ram_search_entry(
    store_dir: &Path,
    key_hash: &str,
    saved_at_ms: u64,
    result: PlatformSearchResultDto,
) {
    let scoped_key = format!("{}|{key_hash}", store_dir.display());
    let tick = RAM_SEARCH_TICK.fetch_add(1, Ordering::Relaxed);
    let mut guard = search_ram_lru().lock();
    if !guard.contains_key(&scoped_key)
        && guard.len() >= MAX_RAM_SEARCH_PAGES
        && let Some(victim) = guard
            .iter()
            .min_by_key(|(_, v)| v.last_hit_tick)
            .map(|(k, _)| k.clone())
    {
        guard.remove(&victim);
    }
    guard.insert(
        scoped_key,
        RamSearchEntry {
            saved_at_ms,
            result,
            last_hit_tick: tick,
        },
    );
}

fn get_ram_search_entry(
    store_dir: &Path,
    key_hash: &str,
) -> Option<(u64, PlatformSearchResultDto)> {
    let scoped_key = format!("{}|{key_hash}", store_dir.display());
    let tick = RAM_SEARCH_TICK.fetch_add(1, Ordering::Relaxed);
    let mut guard = search_ram_lru().lock();
    let hit = guard.get_mut(&scoped_key)?;
    hit.last_hit_tick = tick;
    Some((hit.saved_at_ms, hit.result.clone()))
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CachedPlatformSearchDto {
    pub result: PlatformSearchResultDto,
    pub age_ms: SafeJsUint,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEnrichedEventPayload {
    pub platform: PlatformSource,
    pub zh_summaries: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogIconsWarmedEventPayload {
    pub media_keys_by_url: HashMap<String, String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredSearchSnapshot {
    saved_at_ms: u64,
    result: PlatformSearchResultDto,
}

pub fn persisted_mcim_translations_path(paths: &ResolvedAppPaths) -> PathBuf {
    paths
        .store_dir
        .join("caches")
        .join(MCIM_TRANSLATIONS_FILE_NAME)
}

fn search_cache_dir(store_dir: &Path) -> PathBuf {
    store_dir.join("caches").join(SEARCH_CACHE_DIR_NAME)
}

fn icon_cache_dir(store_dir: &Path) -> PathBuf {
    store_dir.join("caches").join(ICON_CACHE_DIR_NAME)
}

pub fn catalog_icon_media_key_if_cached(store_dir: &Path, raw_url: &str) -> Option<String> {
    let hash = canonical_catalog_icon_hash(raw_url)?;
    let path = icon_cache_dir(store_dir).join(format!("{hash}.bin"));
    let meta = fs::symlink_metadata(&path).ok()?;
    if meta.is_file()
        && !meta.file_type().is_symlink()
        && meta.len() >= 16
        && meta.len() <= (MAX_CATALOG_ICON_BYTES as u64)
    {
        Some(format!("catalog-icon/{hash}"))
    } else {
        None
    }
}

pub fn attach_cached_icon_keys(store_dir: &Path, result: &mut PlatformSearchResultDto) {
    for item in &mut result.items {
        if item.cached_icon_media_key.is_none()
            && let Some(raw_url) = item.icon_url.as_deref()
        {
            item.cached_icon_media_key = catalog_icon_media_key_if_cached(store_dir, raw_url);
        }
    }
}

async fn compute_search_cache_key_and_installed_index(
    db: &Database,
    req: &PlatformSearchReq,
) -> (String, Option<InstalledIndex>) {
    let (mc_ver, loaders, installed_index) = if let Some(inst_id) = req
        .target_instance_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Ok(Some(inst)) = db.get_instance(inst_id).await {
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

    let limit = req.limit.clamp(1, 50);
    let key_material = format!(
        "v1|{}|{:?}|{}|{}|{}|{:?}|{}|{}",
        req.platform.as_str(),
        req.kind,
        req.query.trim().to_lowercase(),
        mc_ver.as_deref().unwrap_or("*"),
        loaders.join(","),
        req.sort,
        req.offset,
        limit
    );
    let mut hasher = Sha256::new();
    hasher.update(key_material.as_bytes());
    (hex::encode(hasher.finalize()), installed_index)
}

pub async fn compute_search_cache_key(db: &Database, req: &PlatformSearchReq) -> String {
    compute_search_cache_key_and_installed_index(db, req)
        .await
        .0
}

pub async fn read_cached_search_snapshot(
    db: &Database,
    store_dir: &Path,
    req: &PlatformSearchReq,
) -> Option<CachedPlatformSearchDto> {
    let (key_hash, installed_index) = compute_search_cache_key_and_installed_index(db, req).await;
    let store_owned = store_dir.to_path_buf();
    let key_owned = key_hash.clone();
    let platform = req.platform;

    let (saved_at_ms, mut result) =
        if let Some(ram_hit) = get_ram_search_entry(store_dir, &key_hash) {
            ram_hit
        } else {
            let file_path = search_cache_dir(store_dir).join(format!("{key_hash}.json"));
            let store_for_put = store_owned.clone();
            let loaded = tokio::task::spawn_blocking(move || -> Option<StoredSearchSnapshot> {
                let bytes = fs::read(&file_path).ok()?;
                serde_json::from_slice(&bytes).ok()
            })
            .await
            .ok()??;
            put_ram_search_entry(
                &store_for_put,
                &key_owned,
                loaded.saved_at_ms,
                loaded.result.clone(),
            );
            (loaded.saved_at_ms, loaded.result)
        };

    let dto = tokio::task::spawn_blocking(move || {
        let ids: Vec<String> = result.items.iter().map(|i| i.project_id.clone()).collect();
        let (zh_hits, _) = peek_cached_mcim_zh_summaries(platform, &ids);

        for item in &mut result.items {
            if item.zh_summary.is_none()
                && let Some(zh) = zh_hits.get(&item.project_id)
            {
                item.zh_summary = Some(zh.clone());
            }
            if item.cached_icon_media_key.is_none()
                && let Some(raw_url) = item.icon_url.as_deref()
            {
                item.cached_icon_media_key =
                    catalog_icon_media_key_if_cached(&store_owned, raw_url);
            }
            item.installed_in_target = false;
            item.installed_version = None;
            if let Some(inst_idx) = &installed_index
                && let Some((_, ver)) =
                    inst_idx.check_match(platform, &item.project_id, &item.slug, None)
            {
                item.installed_in_target = true;
                item.installed_version = Some(ver);
            }
        }

        let now = unix_timestamp_ms();
        let age_ms = now.saturating_sub(saved_at_ms);
        CachedPlatformSearchDto {
            result,
            age_ms: SafeJsUint::new_saturating(age_ms),
        }
    })
    .await
    .ok()?;

    Some(dto)
}

pub fn write_cached_search_snapshot(
    store_dir: &Path,
    key_hash: &str,
    result: &PlatformSearchResultDto,
) {
    let saved_at_ms = unix_timestamp_ms();
    put_ram_search_entry(store_dir, key_hash, saved_at_ms, result.clone());

    let dir = search_cache_dir(store_dir);
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let snapshot = StoredSearchSnapshot {
        saved_at_ms,
        result: result.clone(),
    };
    let Ok(json) = serde_json::to_vec(&snapshot) else {
        return;
    };
    let target = dir.join(format!("{key_hash}.json"));
    let tmp = dir.join(format!(
        "{key_hash}.tmp.{}.{}",
        std::process::id(),
        saved_at_ms
    ));
    if fs::write(&tmp, json).is_ok() {
        let _ = fs::remove_file(&target);
        if fs::rename(&tmp, &target).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
    if SEARCH_WRITE_COUNTER
        .fetch_add(1, Ordering::Relaxed)
        .is_multiple_of(32)
    {
        prune_oldest_files(&dir, "json", MAX_CACHED_SEARCH_PAGES);
    }
}

pub fn patch_cached_search_snapshot_translations(
    store_dir: &Path,
    key_hash: &str,
    zh_map: &HashMap<String, String>,
) {
    if zh_map.is_empty() {
        return;
    }
    let target = search_cache_dir(store_dir).join(format!("{key_hash}.json"));
    let Ok(bytes) = fs::read(&target) else {
        return;
    };
    let Ok(mut stored) = serde_json::from_slice::<StoredSearchSnapshot>(&bytes) else {
        return;
    };
    let mut changed = false;
    for item in &mut stored.result.items {
        if item.zh_summary.is_none()
            && let Some(zh) = zh_map.get(&item.project_id)
            && !zh.is_empty()
        {
            item.zh_summary = Some(zh.clone());
            changed = true;
        }
    }
    if changed {
        put_ram_search_entry(
            store_dir,
            key_hash,
            stored.saved_at_ms,
            stored.result.clone(),
        );
        if let Ok(json) = serde_json::to_vec(&stored) {
            let tmp = target.with_extension(format!(
                "tmp.{}.{}",
                std::process::id(),
                unix_timestamp_ms()
            ));
            if fs::write(&tmp, json).is_ok() {
                let _ = fs::remove_file(&target);
                if fs::rename(&tmp, &target).is_err() {
                    let _ = fs::remove_file(&tmp);
                }
            }
        }
    }
}

fn prune_oldest_files(dir: &Path, ext: &str, max_keep: usize) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(u128, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some(ext) {
                return None;
            }
            let meta = e.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis())
                .unwrap_or(0);
            Some((mtime, p))
        })
        .collect();

    if files.len() <= max_keep {
        return;
    }
    files.sort_by_key(|(mtime, _)| *mtime);
    let remove_count = files.len() - max_keep;
    for (_, p) in files.into_iter().take(remove_count) {
        let _ = fs::remove_file(p);
    }
}

fn inflight_icon_hashes() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

fn icon_warm_semaphore() -> &'static Semaphore {
    static SEM: Semaphore = Semaphore::const_new(6);
    &SEM
}

struct InflightGuard(String);
impl Drop for InflightGuard {
    fn drop(&mut self) {
        inflight_icon_hashes().lock().remove(&self.0);
    }
}

async fn download_and_seal_one_catalog_icon(
    net: &NetClient,
    store_dir: &Path,
    raw_url: &str,
) -> Option<String> {
    let store_probe = store_dir.to_path_buf();
    let url_probe = raw_url.to_string();
    if let Ok(Some(existing)) = tokio::task::spawn_blocking(move || {
        catalog_icon_media_key_if_cached(&store_probe, &url_probe)
    })
    .await
    {
        return Some(existing);
    }
    let hash = canonical_catalog_icon_hash(raw_url)?;
    {
        let mut guard = inflight_icon_hashes().lock();
        if !guard.insert(hash.clone()) {
            return None;
        }
    }
    let _inflight = InflightGuard(hash.clone());
    let _permit = icon_warm_semaphore().acquire().await.ok()?;

    let store_probe2 = store_dir.to_path_buf();
    let url_probe2 = raw_url.to_string();
    if let Ok(Some(existing)) = tokio::task::spawn_blocking(move || {
        catalog_icon_media_key_if_cached(&store_probe2, &url_probe2)
    })
    .await
    {
        return Some(existing);
    }

    let candidates = build_icon_download_candidates(raw_url, net.mirror_preference());
    let dir = icon_cache_dir(store_dir);

    for cand in candidates {
        let resp_res = net
            .send_request_with_proxy_bypass(
                false,
                ICON_CANDIDATE_TIMEOUT,
                "预缓存下载页项目图标",
                |client| client.get(&cand.url),
            )
            .await;
        let Ok(resp) = resp_res else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(bytes) = read_bounded_bytes(
            resp,
            MAX_CATALOG_ICON_BYTES,
            ICON_CANDIDATE_TIMEOUT,
            "catalog_icon",
        )
        .await
        else {
            continue;
        };
        if bytes.len() < 16 || detect_raster_icon_mime(&bytes).is_none() {
            continue;
        }

        let dir_c = dir.clone();
        let hash_c = hash.clone();
        let sealed = tokio::task::spawn_blocking(move || -> bool {
            if fs::create_dir_all(&dir_c).is_err() {
                return false;
            }
            let target = dir_c.join(format!("{hash_c}.bin"));
            let tmp = dir_c.join(format!(
                "{hash_c}.tmp.{}.{}",
                std::process::id(),
                unix_timestamp_ms()
            ));
            if fs::write(&tmp, &bytes).is_ok() {
                let _ = fs::remove_file(&target);
                if fs::rename(&tmp, &target).is_ok() {
                    return true;
                }
                let _ = fs::remove_file(&tmp);
            }
            false
        })
        .await
        .unwrap_or(false);

        if sealed {
            return Some(format!("catalog-icon/{hash}"));
        }
    }
    None
}

/// Concurrently pre-fetches and seals uncached catalog icons onto local SSD (`catalog_icons_v1/*.bin`)
/// and notifies the frontend so subsequent opens/switches render icons from `mcmedia://` in `< 0.5 ms`.
pub async fn warm_catalog_icons_batch(
    app_opt: Option<AppHandle>,
    net: NetClient,
    store_dir: PathBuf,
    raw_urls: Vec<String>,
) {
    let store_probe = store_dir.clone();
    let Ok(unique_urls) = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for u in raw_urls {
            let trimmed = u.trim().to_string();
            if trimmed.is_empty() || !seen.insert(trimmed.clone()) {
                continue;
            }
            if catalog_icon_media_key_if_cached(&store_probe, &trimmed).is_none() {
                out.push(trimmed);
            }
        }
        out
    })
    .await
    else {
        return;
    };
    if unique_urls.is_empty() {
        return;
    }

    let store_arc = Arc::new(store_dir);
    let mut handles = Vec::with_capacity(unique_urls.len());
    for url in unique_urls {
        let net_c = net.clone();
        let store_c = store_arc.clone();
        handles.push(tokio::spawn(async move {
            let key_opt = download_and_seal_one_catalog_icon(&net_c, &store_c, &url).await;
            key_opt.map(|k| (url, k))
        }));
    }

    let mut media_keys_by_url = HashMap::new();
    for h in handles {
        if let Ok(Some((url, key))) = h.await {
            media_keys_by_url.insert(url, key);
        }
    }

    if !media_keys_by_url.is_empty()
        && ICON_BATCH_COUNTER
            .fetch_add(1, Ordering::Relaxed)
            .is_multiple_of(8)
    {
        let prune_dir = icon_cache_dir(&store_arc);
        let _ = tokio::task::spawn_blocking(move || {
            prune_oldest_files(&prune_dir, "bin", MAX_CACHED_CATALOG_ICONS);
        })
        .await;
    }

    if !media_keys_by_url.is_empty()
        && let Some(app) = app_opt
    {
        let _ = app.emit(
            "morphcraft://catalog-icons-warmed",
            CatalogIconsWarmedEventPayload { media_keys_by_url },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual_assets::procedural_blocks::encode_rgba_png;
    use core_db::{CasBlobRow, InstanceFileRow};
    use core_installer::create_vanilla_instance_record;
    use core_modplatform::{PlatformProjectSummaryDto, ResourceKind, SearchSortOrder};
    use core_types::{BootstrapConfig, LaunchStorageMode};

    fn dummy_paths(root: &Path) -> ResolvedAppPaths {
        ResolvedAppPaths {
            mode: LaunchStorageMode::Portable,
            exe_dir: root.to_path_buf(),
            bootstrap_dir: root.to_path_buf(),
            bootstrap_file: root.join("bootstrap.json"),
            data_dir: root.to_path_buf(),
            canonical_data_dir: root.to_path_buf(),
            db_file: root.join("db.sqlite"),
            logs_dir: root.join("logs"),
            backups_dir: root.join("backups"),
            store_dir: root.join("store"),
            instances_dir: root.join("instances"),
            bootstrap_config: BootstrapConfig::default(),
        }
    }

    #[tokio::test]
    async fn persists_search_snapshot_overlays_live_installed_state_and_canonicalizes_icons() {
        let h_mcim =
            canonical_catalog_icon_hash("https://mod.mcimirror.top/data/AANobbMI/icon.png")
                .unwrap();
        let h_off =
            canonical_catalog_icon_hash("https://cdn.modrinth.com/data/AANobbMI/icon.png").unwrap();
        assert_eq!(h_mcim, h_off);

        let h_cf_mcim =
            canonical_catalog_icon_hash("https://mod.mcimirror.top/avatars/10/20/30.png").unwrap();
        let h_cf_off =
            canonical_catalog_icon_hash("https://mediafilez.forgecdn.net/avatars/10/20/30.png")
                .unwrap();
        assert_eq!(h_cf_mcim, h_cf_off);

        let tmp = tempfile::tempdir().unwrap();
        let paths = dummy_paths(tmp.path());
        let db = Database::connect_and_migrate(&paths.db_file, &paths.backups_dir)
            .await
            .unwrap();
        let inst = create_vanilla_instance_record(&db, &paths, "Test1201", "1.20.1")
            .await
            .unwrap();

        // Seal a cached icon on disk
        let icons_dir = icon_cache_dir(&paths.store_dir);
        fs::create_dir_all(&icons_dir).unwrap();
        let png = encode_rgba_png(4, 4, &[200u8; 64]);
        fs::write(icons_dir.join(format!("{h_off}.bin")), &png).unwrap();

        let req = PlatformSearchReq {
            platform: PlatformSource::Modrinth,
            kind: ResourceKind::Mod,
            query: String::new(),
            mc_version: Some("1.20.1".to_string()),
            loader: Some("fabric".to_string()),
            sort: SearchSortOrder::Relevance,
            offset: 0,
            limit: 20,
            target_instance_id: Some(inst.id.clone()),
        };
        let key_hash = compute_search_cache_key(&db, &req).await;

        let sample = PlatformSearchResultDto {
            items: vec![PlatformProjectSummaryDto {
                platform: PlatformSource::Modrinth,
                project_id: "AANobbMI".to_string(),
                slug: "sodium".to_string(),
                title: "Sodium".to_string(),
                zh_title: Some("钠".to_string()),
                abbr: None,
                author: "jellysquid3".to_string(),
                summary: "Modern rendering engine".to_string(),
                zh_summary: None,
                icon_url: Some("https://mod.mcimirror.top/data/AANobbMI/icon.png".to_string()),
                cached_icon_media_key: None,
                downloads: SafeJsUint::new_saturating(1000),
                categories: vec![],
                loaders: vec!["fabric".to_string()],
                mc_versions: vec!["1.20.1".to_string()],
                mcmod_url: None,
                website_url: None,
                installed_in_target: false,
                installed_version: None,
            }],
            total_hits: 1,
            offset: 0,
            limit: 20,
            translated_query: None,
            used_mcmod_dict: false,
        };
        write_cached_search_snapshot(&paths.store_dir, &key_hash, &sample);

        // 1. Before installing Sodium, snapshot returns cached_icon_media_key + installed_in_target == false
        let snap1 = read_cached_search_snapshot(&db, &paths.store_dir, &req)
            .await
            .expect("snapshot hit");
        assert!(!snap1.result.items[0].installed_in_target);
        assert_eq!(
            snap1.result.items[0].cached_icon_media_key.as_deref(),
            Some(format!("catalog-icon/{h_off}")).as_deref()
        );

        // 2. Simulate installing Sodium into SQLite -> same snapshot MUST overlay installed_in_target == true live!
        let sha256 = "2222222222222222222222222222222222222222222222222222222222222222";
        db.upsert_cas_blob(&CasBlobRow {
            sha256: sha256.to_string(),
            sha1: "1111111111111111111111111111111111111111".to_string(),
            murmur2_fingerprint: None,
            file_size: 1024,
            resource_type: "mod".to_string(),
            mod_id: Some("sodium".to_string()),
            mod_name: Some("Sodium".to_string()),
            mod_version: Some("0.5.11".to_string()),
            loader_flags: Some("fabric".to_string()),
            provided_mod_ids_json: None,
            mixin_configs_json: None,
            max_class_major: None,
            icon_sha1: None,
            upstream_source: Some("modrinth".to_string()),
            upstream_project_id: Some("AANobbMI".to_string()),
            upstream_file_id: Some("ver-1".to_string()),
            created_at: 100,
        })
        .await
        .unwrap();
        db.upsert_instance_file(&InstanceFileRow {
            instance_id: inst.id.clone(),
            relative_path: "mods/sodium-fabric-0.5.11.jar".to_string(),
            blob_sha256: sha256.to_string(),
            link_mode: "hardlink".to_string(),
            enabled: true,
            origin: "modrinth".to_string(),
            version_locked: false,
            updated_at: 100,
        })
        .await
        .unwrap();

        let snap2 = read_cached_search_snapshot(&db, &paths.store_dir, &req)
            .await
            .expect("snapshot hit after install");
        assert!(snap2.result.items[0].installed_in_target);
    }
}
