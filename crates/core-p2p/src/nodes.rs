//! Open-source bootstrap/relay node discovery (`terracotta.glavo.site/nodes` + EasyTier public
//! China nodes + user custom nodes) and concurrent RTT probing.

use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use core_db::Database;
use core_net::{CandidateUrl, NetClient, UpstreamPool};
use core_types::{AppError, AppResult, unix_timestamp_ms};
use futures_util::stream::{self, StreamExt};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::net::TcpStream;
use tracing::debug;
use url::Url;

use crate::runtime::cli_binary_name;

pub const P2P_CUSTOM_NODES_KEY: &str = "p2p_custom_nodes";
pub const P2P_CUSTOM_EASYTIER_PATH_KEY: &str = "p2p_custom_easytier_path";
const P2P_TERRACOTTA_CACHE_KEY: &str = "p2p_terracotta_nodes_cache";

const TERRACOTTA_NODES_URL: &str = "https://terracotta.glavo.site/nodes";
const TERRACOTTA_CACHE_TTL_MS: u64 = 6 * 60 * 60 * 1000;
const NODE_FETCH_TIMEOUT: Duration = Duration::from_secs(4);
const NODE_PROBE_TIMEOUT: Duration = Duration::from_millis(2500);
const NODE_RTT_CACHE_TTL: Duration = Duration::from_secs(60);

type ProbedNodesSnapshot = (Instant, Vec<String>, Vec<P2pNodeEndpointDto>);

static TERRACOTTA_BG_REFRESHING: AtomicBool = AtomicBool::new(false);
static PROBED_NODES_CACHE: OnceLock<RwLock<Option<ProbedNodesSnapshot>>> = OnceLock::new();

fn probed_nodes_cache() -> &'static RwLock<Option<ProbedNodesSnapshot>> {
    PROBED_NODES_CACHE.get_or_init(|| RwLock::new(None))
}

/// Built-in Terracotta fallback nodes (ensuring HMCL Terracotta cross-launcher discovery even
/// when `terracotta.glavo.site/nodes` is temporarily unreachable).
pub const FALLBACK_TERRACOTTA_NODES: &[&str] = &[
    "https://etnode.zkitefly.eu.org/node1",
    "https://etnode.zkitefly.eu.org/node2",
];

/// EasyTier community public China bootstrap/relay nodes.
pub const BUILTIN_EASYTIER_PUBLIC_NODES: &[&str] = &[
    "tcp://public.easytier.top:11010",
    "tcp://public2.easytier.cn:54321",
];

const ALLOWED_SCHEMES: &[&str] = &[
    "tcp", "udp", "wg", "ws", "wss", "http", "https", "quic", "txt", "srv",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum P2pNodeSource {
    Custom,
    Terracotta,
    PublicCommunity,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct P2pNodeEndpointDto {
    pub url: String,
    pub source: P2pNodeSource,
    pub rtt_ms: Option<u32>,
    pub reachable: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct P2pSettingsDto {
    pub custom_nodes: Vec<String>,
    pub custom_easytier_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedTerracottaNodes {
    fetched_at_ms: u64,
    urls: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum TerracottaNodeEntry {
    Obj { url: String },
    Str(String),
}

/// Validates an EasyTier peer URI to block whitespace/control-char injection into `easytier.toml`.
pub fn validate_p2p_node_url(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("节点地址不能为空。".to_string()));
    }
    if trimmed.len() > 256 || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(AppError::Validation(format!(
            "节点地址包含非法空白或控制字符：{trimmed}"
        )));
    }
    let parsed = Url::parse(trimmed).map_err(|_| {
        AppError::Validation(format!(
            "节点地址格式无效（例如 tcp://public.easytier.cn:11010）：{trimmed}"
        ))
    })?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if !ALLOWED_SCHEMES.contains(&scheme.as_str()) {
        return Err(AppError::Validation(format!(
            "不支持的节点协议 '{scheme}'，仅支持 tcp/udp/ws/wss/http/https/wg/quic/txt/srv。"
        )));
    }
    if parsed.host_str().is_none() {
        return Err(AppError::Validation(format!(
            "节点地址缺少主机名：{trimmed}"
        )));
    }
    Ok(trimmed.to_string())
}

/// Filters remote community node lists against loopback, unspecified, link-local, or private
/// IP literals so an untrusted remote JSON feed cannot point EasyTier at local services.
pub fn is_safe_remote_community_node_url(url_str: &str) -> bool {
    let Ok(parsed) = Url::parse(url_str) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host_unbracketed = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    if host_unbracketed.eq_ignore_ascii_case("localhost")
        || host_unbracketed
            .to_ascii_lowercase()
            .ends_with(".localhost")
    {
        return false;
    }
    if let Ok(ip) = host_unbracketed.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                !v4.is_loopback()
                    && !v4.is_unspecified()
                    && !v4.is_link_local()
                    && !v4.is_private()
                    && !v4.is_multicast()
            }
            IpAddr::V6(v6) => {
                !v6.is_loopback()
                    && !v6.is_unspecified()
                    && !v6.is_unicast_link_local()
                    && !v6.is_unique_local()
                    && !v6.is_multicast()
            }
        };
    }
    true
}

pub async fn get_p2p_settings(db: &Database) -> AppResult<P2pSettingsDto> {
    let custom_nodes: Vec<String> = db
        .get_setting(P2P_CUSTOM_NODES_KEY)
        .await
        .unwrap_or(None)
        .unwrap_or_default();
    let custom_easytier_path: Option<String> = db
        .get_setting(P2P_CUSTOM_EASYTIER_PATH_KEY)
        .await
        .unwrap_or(None);
    Ok(P2pSettingsDto {
        custom_nodes,
        custom_easytier_path,
    })
}

pub async fn save_p2p_settings(
    db: &Database,
    custom_urls: Vec<String>,
    custom_easytier_path: Option<String>,
) -> AppResult<P2pSettingsDto> {
    let mut validated = Vec::new();
    let mut seen = HashSet::new();
    for raw in custom_urls {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let clean = validate_p2p_node_url(trimmed)?;
        if seen.insert(clean.to_ascii_lowercase()) {
            validated.push(clean);
        }
    }
    if validated.len() > 16 {
        return Err(AppError::Validation(
            "最多允许配置 16 个自定义联机节点。".to_string(),
        ));
    }

    let clean_path = custom_easytier_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref p) = clean_path {
        let path = std::path::Path::new(p);
        if !path.is_file() {
            return Err(AppError::Validation(format!(
                "指定的 easytier-core 文件不存在：{p}"
            )));
        }
        let cli_name = cli_binary_name();
        let has_cli = path
            .parent()
            .map(|dir| dir.join(cli_name).is_file())
            .unwrap_or(false);
        if !has_cli {
            return Err(AppError::Validation(format!(
                "自定义联机内核同目录下缺少配套的 {cli_name}，请保持官方解压目录完整。"
            )));
        }
    }

    db.set_setting(P2P_CUSTOM_NODES_KEY, &validated).await?;
    db.set_setting(P2P_CUSTOM_EASYTIER_PATH_KEY, &clean_path)
        .await?;
    *probed_nodes_cache().write() = None;

    Ok(P2pSettingsDto {
        custom_nodes: validated,
        custom_easytier_path: clean_path,
    })
}

async fn refresh_terracotta_nodes_remote(db: &Database, net: &NetClient) -> Option<Vec<String>> {
    let candidates = vec![CandidateUrl {
        url: TERRACOTTA_NODES_URL.to_string(),
        pool: UpstreamPool::Official,
    }];
    match net
        .fetch_json_with_headers::<Vec<TerracottaNodeEntry>>(&candidates, &[], NODE_FETCH_TIMEOUT)
        .await
    {
        Ok(entries) => {
            let mut urls = Vec::new();
            for entry in entries {
                let raw = match entry {
                    TerracottaNodeEntry::Obj { url } => url,
                    TerracottaNodeEntry::Str(url) => url,
                };
                if let Ok(valid) = validate_p2p_node_url(&raw)
                    && is_safe_remote_community_node_url(&valid)
                    && !urls.contains(&valid)
                {
                    urls.push(valid);
                }
            }
            if !urls.is_empty() {
                let _ = db
                    .set_setting(
                        P2P_TERRACOTTA_CACHE_KEY,
                        &CachedTerracottaNodes {
                            fetched_at_ms: unix_timestamp_ms(),
                            urls: urls.clone(),
                        },
                    )
                    .await;
                return Some(urls);
            }
        }
        Err(err) => {
            debug!(error = %err, "Failed to refresh terracotta.glavo.site/nodes; using fallback");
        }
    }
    None
}

/// Zero-blocking SWR node list loader (`< 1 ms` on Create/Join Room):
/// returns persisted or built-in Terracotta nodes immediately and refreshes stale (`> 6h`)
/// remote node lists silently in the background.
async fn load_terracotta_nodes_swr(db: &Database, net: &NetClient) -> Vec<String> {
    let now = unix_timestamp_ms();
    let mut needs_bg_refresh = true;
    let mut immediate_urls: Option<Vec<String>> = None;

    if let Ok(Some(cached)) = db
        .get_setting::<CachedTerracottaNodes>(P2P_TERRACOTTA_CACHE_KEY)
        .await
    {
        let filtered: Vec<String> = cached
            .urls
            .into_iter()
            .filter(|u| is_safe_remote_community_node_url(u))
            .collect();
        if !filtered.is_empty() {
            needs_bg_refresh = now.saturating_sub(cached.fetched_at_ms) >= TERRACOTTA_CACHE_TTL_MS;
            immediate_urls = Some(filtered);
        }
    }

    if needs_bg_refresh
        && TERRACOTTA_BG_REFRESHING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    {
        let db_bg = db.clone();
        let net_bg = net.clone();
        tokio::spawn(async move {
            let _ = refresh_terracotta_nodes_remote(&db_bg, &net_bg).await;
            TERRACOTTA_BG_REFRESHING.store(false, Ordering::Release);
        });
    }

    immediate_urls.unwrap_or_else(|| {
        FALLBACK_TERRACOTTA_NODES
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    })
}

/// Collects the deduplicated ordered list of all bootstrap peers (Custom -> Terracotta -> EasyTier China).
pub async fn collect_bootstrap_nodes(
    db: &Database,
    net: &NetClient,
    probe_rtt: bool,
) -> Vec<P2pNodeEndpointDto> {
    let settings = get_p2p_settings(db).await.unwrap_or(P2pSettingsDto {
        custom_nodes: Vec::new(),
        custom_easytier_path: None,
    });
    let terracotta = load_terracotta_nodes_swr(db, net).await;

    let mut nodes = Vec::new();
    let mut seen = HashSet::new();
    let mut push_unique = |url: String, source: P2pNodeSource| {
        if seen.insert(url.to_ascii_lowercase()) {
            nodes.push(P2pNodeEndpointDto {
                url,
                source,
                rtt_ms: None,
                reachable: None,
            });
        }
    };

    for u in &settings.custom_nodes {
        push_unique(u.clone(), P2pNodeSource::Custom);
    }
    for u in terracotta {
        push_unique(u, P2pNodeSource::Terracotta);
    }
    for &u in BUILTIN_EASYTIER_PUBLIC_NODES {
        push_unique(u.to_string(), P2pNodeSource::PublicCommunity);
    }

    if !probe_rtt {
        return nodes;
    }

    if let Some((ts, cached_custom, cached_probed)) = probed_nodes_cache().read().as_ref()
        && ts.elapsed() < NODE_RTT_CACHE_TTL
        && cached_custom == &settings.custom_nodes
    {
        return cached_probed.clone();
    }

    let mut probed: Vec<P2pNodeEndpointDto> = stream::iter(nodes)
        .map(|mut node| async move {
            let (reachable, rtt_ms) = probe_single_node(&node.url).await;
            node.reachable = Some(reachable);
            node.rtt_ms = rtt_ms;
            node
        })
        .buffer_unordered(8)
        .collect()
        .await;

    probed.sort_by_key(|n| {
        (
            n.source != P2pNodeSource::Custom,
            n.reachable != Some(true),
            n.rtt_ms.unwrap_or(u32::MAX),
        )
    });
    *probed_nodes_cache().write() = Some((Instant::now(), settings.custom_nodes, probed.clone()));
    probed
}

async fn probe_single_node(raw_url: &str) -> (bool, Option<u32>) {
    let Ok(parsed) = Url::parse(raw_url) else {
        return (false, None);
    };
    let Some(host) = parsed.host_str() else {
        return (false, None);
    };
    let scheme = parsed.scheme().to_ascii_lowercase();
    if matches!(scheme.as_str(), "udp" | "wg" | "quic" | "txt" | "srv") {
        let port = parsed.port().unwrap_or(53);
        let lookup_target = format!("{host}:{port}");
        let start = Instant::now();
        let ok = tokio::time::timeout(NODE_PROBE_TIMEOUT, tokio::net::lookup_host(&lookup_target))
            .await
            .ok()
            .and_then(Result::ok)
            .is_some_and(|mut it| it.next().is_some());
        let rtt = (ok && matches!(scheme.as_str(), "txt" | "srv"))
            .then(|| (start.elapsed().as_millis().min(u32::MAX as u128) as u32).max(1));
        return (ok, rtt);
    }

    let default_port = match scheme.as_str() {
        "https" | "wss" => 443,
        "http" | "ws" => 80,
        _ => 11010,
    };
    let port = parsed.port().unwrap_or(default_port);
    let addr = format!("{host}:{port}");

    let start = Instant::now();
    match tokio::time::timeout(NODE_PROBE_TIMEOUT, TcpStream::connect(&addr)).await {
        Ok(Ok(_stream)) => {
            let ms = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
            (true, Some(ms.max(1)))
        }
        _ => (false, None),
    }
}
