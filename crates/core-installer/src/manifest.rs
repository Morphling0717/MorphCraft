use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

use core_net::{CandidateUrl, MetadataVerdict, NetClient};
use core_types::AppResult;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::catalog_disk_cache::{
    CATALOG_CACHE_TTL, read_disk_catalog_snapshot, try_claim_bg_refresh,
    write_disk_catalog_snapshot,
};

pub const MOJANG_VERSION_MANIFEST_V2_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

const VERSION_CATALOG_CACHE_TTL: Duration = CATALOG_CACHE_TTL;
const MC_VERSIONS_DISK_SNAPSHOT: &str = "mc_versions_v1.json";

static VERSION_CATALOG_CACHE: OnceLock<RwLock<Option<(Instant, VersionCatalog)>>> = OnceLock::new();

fn version_catalog_cache() -> &'static RwLock<Option<(Instant, VersionCatalog)>> {
    VERSION_CATALOG_CACHE.get_or_init(|| RwLock::new(None))
}

/// Clears the 5-minute in-memory Minecraft version manifest cache.
pub fn invalidate_version_catalog_cache() {
    if let Ok(mut guard) = version_catalog_cache().write() {
        *guard = None;
    }
}

/// Long-term ecosystem anchor versions highlighted for zero-overload selection (Stage 5-C).
const POPULAR_ECOSYSTEM_VERSIONS: &[&str] =
    &["1.21.4", "1.21.1", "1.20.1", "1.16.5", "1.12.2", "1.7.10"];

#[derive(Debug, Clone, Deserialize)]
pub struct RawVersionManifestV2 {
    pub latest: LatestVersions,
    pub versions: Vec<RawVersionEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LatestVersions {
    pub release: String,
    pub snapshot: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawVersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub version_type: String,
    pub url: String,
    pub release_time: String,
    #[serde(default)]
    pub sha1: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum VersionCategory {
    Release,
    Snapshot,
    AprilFools,
    OldBeta,
    OldAlpha,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MinecraftVersionSummary {
    pub id: String,
    pub category: VersionCategory,
    pub is_popular: bool,
    pub is_latest_release: bool,
    pub release_time: String,
    pub major_group: String,
    pub url: String,
    pub sha1: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VersionCatalog {
    pub latest: LatestVersions,
    pub popular: Vec<MinecraftVersionSummary>,
    pub versions: Vec<MinecraftVersionSummary>,
}

pub async fn fetch_version_catalog(net: &NetClient) -> AppResult<VersionCatalog> {
    if let Ok(guard) = version_catalog_cache().read()
        && let Some((ts, cached)) = guard.as_ref()
        && ts.elapsed() < VERSION_CATALOG_CACHE_TTL
    {
        return Ok(cached.clone());
    }

    if let Some((disk_catalog, is_stale)) =
        read_disk_catalog_snapshot::<VersionCatalog>(MC_VERSIONS_DISK_SNAPSHOT).await
    {
        let seed_instant = if is_stale {
            Instant::now()
                .checked_sub(VERSION_CATALOG_CACHE_TTL.saturating_sub(Duration::from_secs(60)))
                .unwrap_or_else(Instant::now)
        } else {
            Instant::now()
        };
        if let Ok(mut guard) = version_catalog_cache().write() {
            *guard = Some((seed_instant, disk_catalog.clone()));
        }
        if is_stale && let Some(_bg_guard) = try_claim_bg_refresh(MC_VERSIONS_DISK_SNAPSHOT) {
            let net_bg = net.clone();
            tokio::spawn(async move {
                let _hold = _bg_guard;
                let _ = fetch_and_persist_version_catalog(&net_bg).await;
            });
        }
        return Ok(disk_catalog);
    }

    fetch_and_persist_version_catalog(net).await
}

async fn fetch_and_persist_version_catalog(net: &NetClient) -> AppResult<VersionCatalog> {
    let raw: RawVersionManifestV2 = net
        .fetch_json_with_verdict(
            MOJANG_VERSION_MANIFEST_V2_URL,
            |m: &RawVersionManifestV2| {
                if m.versions.is_empty() {
                    MetadataVerdict::StaleMirrorNotSynced
                } else {
                    MetadataVerdict::Accept
                }
            },
        )
        .await?;

    let catalog = build_version_catalog_from_raw(raw);
    if let Ok(mut guard) = version_catalog_cache().write() {
        *guard = Some((Instant::now(), catalog.clone()));
    }
    write_disk_catalog_snapshot(MC_VERSIONS_DISK_SNAPSHOT.to_string(), catalog.clone()).await;
    Ok(catalog)
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) async fn fetch_version_catalog_cached_from_candidates(
    net: &NetClient,
    candidates: &[CandidateUrl],
) -> AppResult<VersionCatalog> {
    if let Ok(guard) = version_catalog_cache().read()
        && let Some((ts, cached)) = guard.as_ref()
        && ts.elapsed() < VERSION_CATALOG_CACHE_TTL
    {
        return Ok(cached.clone());
    }

    let raw: RawVersionManifestV2 = net
        .fetch_json_candidates(
            candidates,
            std::sync::Arc::new(|m: &RawVersionManifestV2| {
                if m.versions.is_empty() {
                    MetadataVerdict::StaleMirrorNotSynced
                } else {
                    MetadataVerdict::Accept
                }
            }),
        )
        .await?;

    let catalog = build_version_catalog_from_raw(raw);
    if let Ok(mut guard) = version_catalog_cache().write() {
        *guard = Some((Instant::now(), catalog.clone()));
    }
    Ok(catalog)
}

fn build_version_catalog_from_raw(raw: RawVersionManifestV2) -> VersionCatalog {
    let mut versions = Vec::with_capacity(raw.versions.len());
    let mut popular = Vec::new();

    for entry in raw.versions {
        let is_latest_release = entry.id == raw.latest.release;
        let category = classify_version(&entry.id, &entry.version_type, &entry.release_time);
        let is_popular =
            is_latest_release || POPULAR_ECOSYSTEM_VERSIONS.contains(&entry.id.as_str());
        let major_group = derive_major_group(&entry.id, category);

        let summary = MinecraftVersionSummary {
            id: entry.id,
            category,
            is_popular,
            is_latest_release,
            release_time: entry.release_time,
            major_group,
            url: entry.url,
            sha1: entry.sha1,
        };
        if is_popular {
            popular.push(summary.clone());
        }
        versions.push(summary);
    }

    VersionCatalog {
        latest: raw.latest,
        popular,
        versions,
    }
}

fn classify_version(id: &str, raw_type: &str, release_time: &str) -> VersionCategory {
    match raw_type {
        "release" => VersionCategory::Release,
        "old_beta" => VersionCategory::OldBeta,
        "old_alpha" => VersionCategory::OldAlpha,
        _ => {
            // April Fools heuristic: known prank IDs or non-standard snapshots released Mar 31..Apr 2
            let lower = id.to_ascii_lowercase();
            let is_known_prank = lower.contains("infinite")
                || lower.contains("potato")
                || lower.contains("vote")
                || lower.contains("craftmine")
                || lower.contains("3d")
                || lower.contains("loveandhugs")
                || lower == "15w14a"
                || lower == "22w13oneblockatatime";
            let is_april_window = release_time
                .get(5..10)
                .is_some_and(|mmdd| mmdd == "03-31" || mmdd == "04-01" || mmdd == "04-02")
                && !looks_like_standard_weekly_snapshot(&lower);

            if is_known_prank || is_april_window {
                VersionCategory::AprilFools
            } else {
                VersionCategory::Snapshot
            }
        }
    }
}

fn looks_like_standard_weekly_snapshot(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    bytes.len() == 6
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[2] == b'w'
        && bytes[3].is_ascii_digit()
        && bytes[4].is_ascii_digit()
        && bytes[5].is_ascii_alphabetic()
}

/// Groups versions by `1.21`, `1.20`, ..., or Mojang 2026+ `26.x` calendar families.
pub fn derive_major_group(id: &str, category: VersionCategory) -> String {
    if category != VersionCategory::Release {
        return match category {
            VersionCategory::Snapshot => "快照版".to_string(),
            VersionCategory::AprilFools => "愚人节彩蛋".to_string(),
            VersionCategory::OldBeta => "远古 Beta".to_string(),
            VersionCategory::OldAlpha => "远古 Alpha".to_string(),
            VersionCategory::Release => unreachable!(),
        };
    }

    let mut parts = id.split('.');
    let first = parts.next().unwrap_or(id);
    if let Ok(major_num) = first.parse::<u32>()
        && major_num >= 26
    {
        return format!("{major_num}.x");
    }
    match parts.next() {
        Some(minor) => format!("{first}.{minor}"),
        None => first.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_net::{MirrorPreference, UpstreamPool};
    use core_types::{NetworkProxyConfig, ProxyMode};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn version_catalog_uses_in_memory_cache_on_repeat_calls() {
        invalidate_version_catalog_cache();

        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = hits.clone();
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let hits = hits_clone.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 512];
                    let _ = stream.read(&mut buf).await;
                    hits.fetch_add(1, Ordering::SeqCst);
                    let body = br#"{"latest":{"release":"1.21.4","snapshot":"25w02a"},"versions":[{"id":"1.21.4","type":"release","url":"https://example.invalid/1.21.4.json","releaseTime":"2024-12-03T10:00:00+00:00"}]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.write_all(body).await;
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
        let cands = [CandidateUrl {
            url: format!("http://{addr}/version_manifest_v2.json"),
            pool: UpstreamPool::Official,
        }];

        let first = fetch_version_catalog_cached_from_candidates(&net, &cands)
            .await
            .expect("first fetch");
        let second = fetch_version_catalog_cached_from_candidates(&net, &cands)
            .await
            .expect("cached fetch");

        assert_eq!(first.latest.release, "1.21.4");
        assert_eq!(second.versions.len(), 1);
        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "second fetch must hit 5-minute in-memory cache"
        );
        invalidate_version_catalog_cache();
    }
}
