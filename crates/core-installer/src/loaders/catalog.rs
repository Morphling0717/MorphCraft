use std::collections::{HashMap, HashSet};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

use core_net::{
    BMCLAPI_ROOT, CandidateUrl, MirrorPreference, NEOFORGE_FORGECDN_ROOT, NetClient, UpstreamPool,
    bmclapi_forge_lookup_mc, bmclapi_optifine_mc_version,
};
use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;
use tracing::warn;

use crate::component::{LoaderKind, compare_versions};
use crate::loaders::liteloader::builtin_liteloader_versions_for_mc;

const CATALOG_CACHE_TTL: Duration = Duration::from_secs(300);

type LoaderCacheMap = HashMap<(String, LoaderKind, bool), (Instant, Vec<LoaderVersionSummary>)>;
type NeoForgeRawCacheMap = HashMap<String, (Instant, Vec<String>)>;

fn loader_catalog_cache() -> &'static RwLock<LoaderCacheMap> {
    static CACHE: OnceLock<RwLock<LoaderCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn neoforge_raw_cache() -> &'static RwLock<NeoForgeRawCacheMap> {
    static CACHE: OnceLock<RwLock<NeoForgeRawCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn get_cached_loader_list(
    mc_version: &str,
    loader: LoaderKind,
    pref: MirrorPreference,
) -> Option<Vec<LoaderVersionSummary>> {
    let is_off = pref == MirrorPreference::OfficialOnly;
    let guard = loader_catalog_cache().read().ok()?;
    let (ts, data) = guard.get(&(mc_version.to_string(), loader, is_off))?;
    if ts.elapsed() < CATALOG_CACHE_TTL {
        Some(data.clone())
    } else {
        None
    }
}

fn put_cached_loader_list(
    mc_version: &str,
    loader: LoaderKind,
    pref: MirrorPreference,
    list: &[LoaderVersionSummary],
) {
    let is_off = pref == MirrorPreference::OfficialOnly;
    if let Ok(mut guard) = loader_catalog_cache().write() {
        guard.insert(
            (mc_version.to_string(), loader, is_off),
            (Instant::now(), list.to_vec()),
        );
    }
}

fn get_cached_neoforge_raw(artifact: &str) -> Option<Vec<String>> {
    let guard = neoforge_raw_cache().read().ok()?;
    let (ts, data) = guard.get(artifact)?;
    if ts.elapsed() < CATALOG_CACHE_TTL {
        Some(data.clone())
    } else {
        None
    }
}

fn put_cached_neoforge_raw(artifact: &str, versions: &[String]) {
    if let Ok(mut guard) = neoforge_raw_cache().write() {
        guard.insert(artifact.to_string(), (Instant::now(), versions.to_vec()));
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
/// using 5-minute in-memory caching + sub-second hedged multi-source racing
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

    let list = match loader {
        LoaderKind::Fabric => fetch_fabric_versions(net, mc_version).await?,
        LoaderKind::Quilt => fetch_quilt_versions(net, mc_version).await?,
        LoaderKind::Forge => fetch_forge_versions(net, mc_version).await?,
        LoaderKind::NeoForge => fetch_neoforge_versions(net, mc_version).await?,
        LoaderKind::OptiFine => fetch_optifine_versions(net, mc_version).await?,
        LoaderKind::Vanilla | LoaderKind::LiteLoader => unreachable!(),
    };

    if !list.is_empty() {
        put_cached_loader_list(mc_version, loader, pref, &list);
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

#[derive(Debug, Deserialize)]
struct BmclForgeItem {
    version: String,
    #[serde(default)]
    build: u64,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    modified: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ForgePromotionsSlim {
    promos: HashMap<String, String>,
}

async fn fetch_forge_versions(
    net: &NetClient,
    mc_version: &str,
) -> AppResult<Vec<LoaderVersionSummary>> {
    if net.mirror_preference() != MirrorPreference::OfficialOnly {
        let lookup_mc = bmclapi_forge_lookup_mc(mc_version);
        let bmcl_url = format!("{BMCLAPI_ROOT}/forge/minecraft/{lookup_mc}");
        let bmcl_cands = [CandidateUrl {
            url: bmcl_url,
            pool: UpstreamPool::Bmclapi,
        }];

        match net
            .fetch_json_from_candidates::<Vec<BmclForgeItem>>(&bmcl_cands)
            .await
        {
            Ok(mut items) => {
                items.sort_by(|a, b| {
                    b.build
                        .cmp(&a.build)
                        .then_with(|| compare_versions(&b.version, &a.version))
                });
                return Ok(items
                    .into_iter()
                    .enumerate()
                    .map(|(idx, it)| LoaderVersionSummary {
                        version: it.version,
                        mc_version: mc_version.to_string(),
                        loader: LoaderKind::Forge,
                        recommended: idx == 0,
                        release_time: it.modified,
                        branch: it.branch,
                        of_type: None,
                        of_patch: None,
                    })
                    .collect());
            }
            Err(bmcl_err) => {
                warn!(mc = %mc_version, error = %bmcl_err, "BMCLAPI Forge catalog failed; falling back to official promotions_slim.json");
            }
        }
    }

    // Official fallback (`files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json`, ~300ms)
    let promo_url =
        "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json";
    let promos: ForgePromotionsSlim = net.fetch_json(promo_url).await.map_err(|e| {
        AppError::Internal(format!(
            "拉取 Minecraft {mc_version} 的 Forge 版本列表失败: {e}"
        ))
    })?;

    let mut out = Vec::new();
    let rec_key = format!("{mc_version}-recommended");
    let lat_key = format!("{mc_version}-latest");
    if let Some(rec) = promos.promos.get(&rec_key) {
        out.push(LoaderVersionSummary {
            version: rec.clone(),
            mc_version: mc_version.to_string(),
            loader: LoaderKind::Forge,
            recommended: true,
            release_time: None,
            branch: None,
            of_type: None,
            of_patch: None,
        });
    }
    if let Some(lat) = promos.promos.get(&lat_key)
        && !out.iter().any(|v| &v.version == lat)
    {
        out.push(LoaderVersionSummary {
            version: lat.clone(),
            mc_version: mc_version.to_string(),
            loader: LoaderKind::Forge,
            recommended: out.is_empty(),
            release_time: None,
            branch: None,
            of_type: None,
            of_patch: None,
        });
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
struct BmclNeoForgeItem {
    version: String,
}

#[derive(Debug, Deserialize)]
struct NeoForgeMavenVersionsResp {
    versions: Vec<String>,
}

/// Decodes all three generations of NeoForge version strings into their target Minecraft version
/// (Stage 4-A HMCL `NeoForgeRemoteVersion`, including Mojang 2026+ `26.x` calendar versions!):
/// - `1.20.1-47.1.x` -> `"1.20.1"` (legacy 1.20.1 fork)
/// - `0.24w14potato.x` -> `"24w14potato"` (April Fools snapshots)
/// - `20.2..21.x` -> `"1.20.2"` / `"1.21"` / `"1.21.1"` (`1 <= major < 26`)
/// - `26.1.0.x` / `26.1.2.x` / `26.2.0.1+snapshot-2` -> `"26.1"` / `"26.1.2"` / `"26.2-snapshot-2"` (`major >= 26`, NO `"1."` prefix!)
pub fn neoforge_version_to_mc_version(nf_version: &str) -> Option<String> {
    let clean = nf_version.trim();
    if clean.starts_with("1.20.1-") || clean.starts_with("47.") {
        return Some("1.20.1".to_string());
    }

    let (base, plus_suffix) = match clean.split_once('+') {
        Some((b, p)) => (b, Some(p)),
        None => (clean, None),
    };
    let core = base.split('-').next().unwrap_or(base);
    let segs: Vec<&str> = core.split('.').collect();
    if segs.len() < 2 {
        return None;
    }

    let major: u32 = segs[0].parse().ok()?;
    if major == 0 {
        // April Fools snapshot: `0.<snapshot_id>.<build>`
        return Some(segs[1].to_string());
    }

    if major < 26 {
        let minor: u32 = segs[1].parse().ok()?;
        return if minor == 0 {
            Some(format!("1.{major}"))
        } else {
            Some(format!("1.{major}.{minor}"))
        };
    }

    // Mojang 2026+ calendar versions (`major >= 26`): no `"1."` prefix!
    let minor: u32 = segs[1].parse().ok()?;
    let patch: u32 = segs.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut mc = if patch == 0 {
        format!("{major}.{minor}")
    } else {
        format!("{major}.{minor}.{patch}")
    };
    if let Some(suf) = plus_suffix.filter(|s| !s.is_empty()) {
        mc.push('-');
        mc.push_str(suf);
    }
    Some(mc)
}

async fn fetch_neoforge_versions(
    net: &NetClient,
    mc_version: &str,
) -> AppResult<Vec<LoaderVersionSummary>> {
    let artifact = if mc_version == "1.20.1" {
        "forge"
    } else {
        "neoforge"
    };

    // 0. Fast-path: global 26KB NeoForge Maven index already cached in memory -> 0ms!
    if let Some(all_versions) = get_cached_neoforge_raw(artifact) {
        let mut matched: Vec<String> = all_versions
            .into_iter()
            .filter(|v| neoforge_version_to_mc_version(v).as_deref() == Some(mc_version))
            .collect();
        matched.sort_by(|a, b| compare_versions(b, a));
        return Ok(build_neoforge_summaries(mc_version, matched));
    }

    // 1. Concurrent race between:
    //    - Branch A: ForgeCDN + Official Maven hedged (`~350ms`, returns ALL MC versions in one 26KB JSON!)
    //    - Branch B: BMCLAPI `/neoforge/list/{mc}` (domestic mirror fallback when ForgeCDN/Official blocked)
    // Whichever responds first immediately wins and cancels the slower/stalled branch!
    let maven_cands = vec![
        CandidateUrl {
            url: format!(
                "{NEOFORGE_FORGECDN_ROOT}/api/maven/versions/releases/net/neoforged/{artifact}"
            ),
            pool: UpstreamPool::Official,
        },
        CandidateUrl {
            url: format!(
                "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/{artifact}"
            ),
            pool: UpstreamPool::Official,
        },
    ];
    if net.mirror_preference() == MirrorPreference::OfficialOnly {
        let resp: NeoForgeMavenVersionsResp = net.fetch_json_from_candidates(&maven_cands).await?;
        put_cached_neoforge_raw(artifact, &resp.versions);
        let mut matched: Vec<String> = resp
            .versions
            .into_iter()
            .filter(|v| neoforge_version_to_mc_version(v).as_deref() == Some(mc_version))
            .collect();
        matched.sort_by(|a, b| compare_versions(b, a));
        return Ok(build_neoforge_summaries(mc_version, matched));
    }
    let bmcl_cands = vec![CandidateUrl {
        url: format!("{BMCLAPI_ROOT}/neoforge/list/{mc_version}"),
        pool: UpstreamPool::Bmclapi,
    }];

    race_neoforge_candidates(net, mc_version, artifact, maven_cands, bmcl_cands).await
}

async fn race_neoforge_candidates(
    net: &NetClient,
    mc_version: &str,
    artifact: &str,
    maven_cands: Vec<CandidateUrl>,
    bmcl_cands: Vec<CandidateUrl>,
) -> AppResult<Vec<LoaderVersionSummary>> {
    let net_a = net.clone();
    let net_b = net.clone();
    let mc_owned = mc_version.to_string();
    let art_owned = artifact.to_string();

    let mut fut_maven = Box::pin(async move {
        let resp: NeoForgeMavenVersionsResp =
            net_a.fetch_json_from_candidates(&maven_cands).await?;
        put_cached_neoforge_raw(&art_owned, &resp.versions);
        let mut matched: Vec<String> = resp
            .versions
            .into_iter()
            .filter(|v| neoforge_version_to_mc_version(v).as_deref() == Some(mc_owned.as_str()))
            .collect();
        matched.sort_by(|a, b| compare_versions(b, a));
        Ok::<Vec<LoaderVersionSummary>, AppError>(build_neoforge_summaries(&mc_owned, matched))
    });

    let mc_owned_b = mc_version.to_string();
    let mut fut_bmcl = Box::pin(async move {
        let items: Vec<BmclNeoForgeItem> = net_b.fetch_json_from_candidates(&bmcl_cands).await?;
        if items.is_empty() {
            return Err(AppError::Internal(
                "BMCLAPI 暂未收录该版本的 NeoForge 列表，等待官方/ForgeCDN 源".to_string(),
            ));
        }
        let mut versions: Vec<String> = items.into_iter().map(|i| i.version).collect();
        versions.sort_by(|a, b| compare_versions(b, a));
        Ok::<Vec<LoaderVersionSummary>, AppError>(build_neoforge_summaries(&mc_owned_b, versions))
    });

    tokio::select! {
        res_a = &mut fut_maven => {
            if let Ok(list) = res_a {
                return Ok(list);
            }
            fut_bmcl.await
        }
        res_b = &mut fut_bmcl => {
            if let Ok(list) = res_b {
                return Ok(list);
            }
            fut_maven.await
        }
    }
}

fn build_neoforge_summaries(mc_version: &str, versions: Vec<String>) -> Vec<LoaderVersionSummary> {
    let mut marked_rec = false;
    versions
        .into_iter()
        .map(|v| {
            let is_beta = v.contains("beta") || v.contains("alpha");
            let rec = !is_beta && !marked_rec;
            if rec {
                marked_rec = true;
            }
            LoaderVersionSummary {
                version: v,
                mc_version: mc_version.to_string(),
                loader: LoaderKind::NeoForge,
                recommended: rec,
                release_time: None,
                branch: None,
                of_type: None,
                of_patch: None,
            }
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct BmclOptiFineItem {
    #[serde(rename = "type")]
    of_type: String,
    patch: String,
}

async fn fetch_optifine_versions(
    net: &NetClient,
    mc_version: &str,
) -> AppResult<Vec<LoaderVersionSummary>> {
    let lookup_mc = bmclapi_optifine_mc_version(mc_version);
    if net.mirror_preference() == MirrorPreference::OfficialOnly {
        let html = net
            .fetch_html_direct("https://optifine.net/downloads", Duration::from_secs(12))
            .await?;
        return Ok(parse_official_optifine_downloads_html(
            &html, mc_version, &lookup_mc,
        ));
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_all_three_neoforge_version_generations_including_26_x() {
        assert_eq!(
            neoforge_version_to_mc_version("1.20.1-47.1.106").as_deref(),
            Some("1.20.1")
        );
        assert_eq!(
            neoforge_version_to_mc_version("0.24w14potato.5-beta").as_deref(),
            Some("24w14potato")
        );
        assert_eq!(
            neoforge_version_to_mc_version("20.4.237").as_deref(),
            Some("1.20.4")
        );
        assert_eq!(
            neoforge_version_to_mc_version("21.0.167").as_deref(),
            Some("1.21")
        );
        assert_eq!(
            neoforge_version_to_mc_version("21.1.93").as_deref(),
            Some("1.21.1")
        );
        assert_eq!(
            neoforge_version_to_mc_version("26.1.0.4").as_deref(),
            Some("26.1")
        );
        assert_eq!(
            neoforge_version_to_mc_version("26.1.2.15").as_deref(),
            Some("26.1.2")
        );
        assert_eq!(
            neoforge_version_to_mc_version("26.2.0.1+snapshot-2").as_deref(),
            Some("26.2-snapshot-2")
        );
    }

    #[tokio::test]
    async fn neoforge_race_ignores_empty_bmclapi_array_and_awaits_authoritative_maven() {
        use core_net::MirrorPreference;
        use core_types::{NetworkProxyConfig, ProxyMode};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // BMCLAPI responds instantly (1ms) with stale empty array `[]`
        let bmcl_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind bmcl");
        let bmcl_addr = bmcl_listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((mut s, _)) = bmcl_listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 512];
                    let _ = s.read(&mut buf).await;
                    let _ = s
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n[]",
                        )
                        .await;
                });
            }
        });

        // Authoritative Maven takes 80ms and returns the real 1.21.4 release list
        let maven_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind maven");
        let maven_addr = maven_listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((mut s, _)) = maven_listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 512];
                    let _ = s.read(&mut buf).await;
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    let body = br#"{"versions":["21.4.120-beta","21.4.161","21.1.93"]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                    let _ = s.write_all(body).await;
                });
            }
        });

        let net = NetClient::new(
            &NetworkProxyConfig {
                mode: ProxyMode::Direct,
                url: None,
            },
            MirrorPreference::SmartDomestic,
            8,
        )
        .expect("net");

        let list = race_neoforge_candidates(
            &net,
            "1.21.4",
            "neoforge-test-isolated",
            vec![CandidateUrl {
                url: format!("http://{maven_addr}/versions"),
                pool: UpstreamPool::Official,
            }],
            vec![CandidateUrl {
                url: format!("http://{bmcl_addr}/list/1.21.4"),
                pool: UpstreamPool::Bmclapi,
            }],
        )
        .await
        .expect("authoritative maven must win over stale empty BMCLAPI array");

        assert_eq!(list.len(), 2);
        assert_eq!(list[0].version, "21.4.161");
        assert!(list[0].recommended);
    }
}
