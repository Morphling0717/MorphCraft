use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};
use std::time::Instant;

use core_net::{
    BMCLAPI_ROOT, CandidateUrl, MirrorPreference, NEOFORGE_FORGECDN_ROOT, NetClient, UpstreamPool,
    bmclapi_forge_lookup_mc,
};
use core_types::{AppError, AppResult};
use serde::Deserialize;
use tracing::warn;

use crate::component::{LoaderKind, compare_versions};

use super::{CATALOG_CACHE_TTL, LoaderVersionSummary};

type NeoForgeRawCacheMap = HashMap<String, (Instant, Vec<String>)>;

fn neoforge_raw_cache() -> &'static RwLock<NeoForgeRawCacheMap> {
    static CACHE: OnceLock<RwLock<NeoForgeRawCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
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

async fn fetch_forge_from_bmclapi(
    net: &NetClient,
    mc_version: &str,
) -> AppResult<Vec<LoaderVersionSummary>> {
    let lookup_mc = bmclapi_forge_lookup_mc(mc_version);
    let bmcl_url = format!("{BMCLAPI_ROOT}/forge/minecraft/{lookup_mc}");
    let bmcl_cands = [CandidateUrl {
        url: bmcl_url,
        pool: UpstreamPool::Bmclapi,
    }];
    let mut items: Vec<BmclForgeItem> = net.fetch_json_from_candidates(&bmcl_cands).await?;
    items.sort_by(|a, b| {
        b.build
            .cmp(&a.build)
            .then_with(|| compare_versions(&b.version, &a.version))
    });
    Ok(items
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
        .collect())
}

async fn fetch_forge_from_official(
    net: &NetClient,
    mc_version: &str,
) -> AppResult<Vec<LoaderVersionSummary>> {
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

pub(super) async fn fetch_forge_versions(
    net: &NetClient,
    mc_version: &str,
) -> AppResult<Vec<LoaderVersionSummary>> {
    match net.mirror_preference() {
        MirrorPreference::OfficialOnly => fetch_forge_from_official(net, mc_version).await,
        MirrorPreference::OfficialFirst => match fetch_forge_from_official(net, mc_version).await {
            Ok(list) if !list.is_empty() => Ok(list),
            Ok(_) => Ok(fetch_forge_from_bmclapi(net, mc_version)
                .await
                .unwrap_or_default()),
            Err(off_err) => {
                warn!(
                    mc = %mc_version,
                    error = %off_err,
                    "Official Forge promotions failed under OfficialFirst; falling back to BMCLAPI"
                );
                fetch_forge_from_bmclapi(net, mc_version)
                        .await
                        .map_err(|bmcl_err| {
                            AppError::Internal(format!(
                                "拉取 Minecraft {mc_version} 的 Forge 版本列表失败 (Official: {off_err}; BMCLAPI: {bmcl_err})"
                            ))
                        })
            }
        },
        MirrorPreference::SmartDomestic => match fetch_forge_from_bmclapi(net, mc_version).await {
            Ok(list) if !list.is_empty() => Ok(list),
            Ok(_) => Ok(fetch_forge_from_official(net, mc_version)
                .await
                .unwrap_or_default()),
            Err(bmcl_err) => {
                warn!(
                    mc = %mc_version,
                    error = %bmcl_err,
                    "BMCLAPI Forge catalog failed; falling back to official promotions_slim.json"
                );
                fetch_forge_from_official(net, mc_version).await
            }
        },
    }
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

async fn fetch_neoforge_from_official(
    net: &NetClient,
    mc_version: &str,
    artifact: &str,
    maven_cands: &[CandidateUrl],
) -> AppResult<Vec<LoaderVersionSummary>> {
    let resp: NeoForgeMavenVersionsResp = net.fetch_json_from_candidates(maven_cands).await?;
    put_cached_neoforge_raw(artifact, &resp.versions);
    let mut matched: Vec<String> = resp
        .versions
        .into_iter()
        .filter(|v| neoforge_version_to_mc_version(v).as_deref() == Some(mc_version))
        .collect();
    matched.sort_by(|a, b| compare_versions(b, a));
    Ok(build_neoforge_summaries(mc_version, matched))
}

async fn fetch_neoforge_from_bmclapi_fallback(
    net: &NetClient,
    mc_version: &str,
    bmcl_cands: &[CandidateUrl],
) -> AppResult<Vec<LoaderVersionSummary>> {
    let items: Vec<BmclNeoForgeItem> = net.fetch_json_from_candidates(bmcl_cands).await?;
    let mut versions: Vec<String> = items.into_iter().map(|i| i.version).collect();
    versions.sort_by(|a, b| compare_versions(b, a));
    Ok(build_neoforge_summaries(mc_version, versions))
}

pub(super) async fn fetch_neoforge_versions(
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

    let pref = net.mirror_preference();
    let maven_cands = if pref == MirrorPreference::SmartDomestic {
        vec![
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
        ]
    } else {
        vec![
            CandidateUrl {
                url: format!(
                    "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/{artifact}"
                ),
                pool: UpstreamPool::Official,
            },
            CandidateUrl {
                url: format!(
                    "{NEOFORGE_FORGECDN_ROOT}/api/maven/versions/releases/net/neoforged/{artifact}"
                ),
                pool: UpstreamPool::Official,
            },
        ]
    };

    let bmcl_cands = vec![CandidateUrl {
        url: format!("{BMCLAPI_ROOT}/neoforge/list/{mc_version}"),
        pool: UpstreamPool::Bmclapi,
    }];

    match pref {
        MirrorPreference::OfficialOnly => {
            fetch_neoforge_from_official(net, mc_version, artifact, &maven_cands).await
        }
        MirrorPreference::OfficialFirst => {
            match fetch_neoforge_from_official(net, mc_version, artifact, &maven_cands).await {
                Ok(list) => Ok(list),
                Err(off_err) => {
                    warn!(
                        mc = %mc_version,
                        error = %off_err,
                        "Official NeoForge Maven/ForgeCDN failed under OfficialFirst; falling back to BMCLAPI"
                    );
                    fetch_neoforge_from_bmclapi_fallback(net, mc_version, &bmcl_cands)
                        .await
                        .map_err(|bmcl_err| {
                            AppError::Internal(format!(
                                "拉取 NeoForge 版本列表失败 (Official: {off_err}; BMCLAPI: {bmcl_err})"
                            ))
                        })
                }
            }
        }
        MirrorPreference::SmartDomestic => {
            race_neoforge_candidates(net, mc_version, artifact, maven_cands, bmcl_cands).await
        }
    }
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
        fetch_neoforge_from_official(&net_a, &mc_owned, &art_owned, &maven_cands).await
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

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
        use core_types::{NetworkProxyConfig, ProxyMode};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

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
