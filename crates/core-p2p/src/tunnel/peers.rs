use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::process::Command;

#[cfg(windows)]
use super::CREATE_NO_WINDOW;
use super::HOST_HOSTNAME_PREFIX;

const CLI_QUERY_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PeerConnectionKind {
    Local,
    Direct,
    Relay,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EasyTierPeerInfo {
    pub peer_id: String,
    pub ipv4: String,
    pub hostname: String,
    pub connection_kind: PeerConnectionKind,
    pub cost_raw: String,
    pub rtt_ms: Option<u32>,
    pub loss_rate_percent: Option<f32>,
    pub tunnel_proto: String,
    pub nat_type: String,
    pub version: String,
}

#[derive(Debug, Clone)]
pub struct DiscoveredHostEndpoint {
    pub host_ipv4: String,
    pub scaffolding_port: u16,
    pub peer_id: String,
    pub connection_kind: PeerConnectionKind,
    pub rtt_ms: Option<u32>,
}

/// Queries live EasyTier peers via `easytier-cli -p 127.0.0.1:<rpc_port> -o json peer`
/// (with resilient fallback to ASCII table parsing).
pub async fn query_easytier_peers(
    cli_path: &Path,
    rpc_port: u16,
) -> AppResult<Vec<EasyTierPeerInfo>> {
    let mut cmd = Command::new(cli_path);
    cmd.arg("-p")
        .arg(format!("127.0.0.1:{rpc_port}"))
        .arg("-o")
        .arg("json")
        .arg("peer")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = tokio::time::timeout(CLI_QUERY_TIMEOUT, cmd.output())
        .await
        .map_err(|_| AppError::Network {
            context: "查询 EasyTier 节点状态超时".to_string(),
            detail: "easytier-cli timeout".to_string(),
        })?
        .map_err(|e| AppError::io("执行 easytier-cli", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::Network {
            context: "查询 EasyTier 节点列表失败".to_string(),
            detail: stderr.trim().to_string(),
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_easytier_peers_output(&stdout)
}

#[derive(Debug, Deserialize)]
struct RawEasyTierPeerJson {
    #[serde(default)]
    ipv4: String,
    #[serde(default)]
    cidr: String,
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    cost: String,
    #[serde(default)]
    lat_ms: String,
    #[serde(default)]
    loss_rate: String,
    #[serde(default)]
    tunnel_proto: String,
    #[serde(default)]
    nat_type: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    version: String,
}

/// Parses `easytier-cli -o json peer` JSON (or fallback ASCII table output).
pub fn parse_easytier_peers_output(raw: &str) -> AppResult<Vec<EasyTierPeerInfo>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    if trimmed.starts_with('[')
        && let Ok(rows) = serde_json::from_str::<Vec<RawEasyTierPeerJson>>(trimmed)
    {
        return Ok(rows
            .into_iter()
            .map(|r| {
                let ipv4 = if !r.ipv4.trim().is_empty() {
                    r.ipv4.trim().to_string()
                } else {
                    r.cidr
                        .split('/')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .to_string()
                };
                let connection_kind = classify_peer_cost(&r.cost);
                let rtt_ms = parse_rtt_ms(&r.lat_ms);
                let loss_rate_percent = parse_loss_rate(&r.loss_rate);
                EasyTierPeerInfo {
                    peer_id: r.id.trim().to_string(),
                    ipv4,
                    hostname: r.hostname.trim().to_string(),
                    connection_kind,
                    cost_raw: r.cost.trim().to_string(),
                    rtt_ms,
                    loss_rate_percent,
                    tunnel_proto: r.tunnel_proto.trim().to_string(),
                    nat_type: r.nat_type.trim().to_string(),
                    version: r.version.trim().to_string(),
                }
            })
            .collect());
    }

    let mut out = Vec::new();
    for line in trimmed.lines() {
        let l = line.trim();
        if !l.starts_with('|') {
            continue;
        }
        let cols: Vec<&str> = l.trim_matches('|').split('|').map(str::trim).collect();
        if cols.len() < 4 || cols[0].eq_ignore_ascii_case("ipv4") {
            continue;
        }
        let ipv4 = cols[0]
            .split('/')
            .next()
            .unwrap_or_default()
            .trim()
            .to_string();
        let hostname = cols[1].to_string();
        let cost = cols[2].to_string();
        let rtt_ms = parse_rtt_ms(cols[3]);
        let loss_rate_percent = cols.get(4).and_then(|s| parse_loss_rate(s));
        let tunnel_proto = cols.get(7).copied().unwrap_or_default().to_string();
        let nat_type = cols.get(8).copied().unwrap_or_default().to_string();
        let version = cols.get(9).copied().unwrap_or_default().to_string();
        out.push(EasyTierPeerInfo {
            peer_id: String::new(),
            ipv4,
            hostname,
            connection_kind: classify_peer_cost(&cost),
            cost_raw: cost,
            rtt_ms,
            loss_rate_percent,
            tunnel_proto,
            nat_type,
            version,
        });
    }
    Ok(out)
}

fn classify_peer_cost(cost: &str) -> PeerConnectionKind {
    let lower = cost.trim().to_ascii_lowercase();
    if lower == "local" {
        PeerConnectionKind::Local
    } else if lower == "p2p" || lower == "direct" {
        PeerConnectionKind::Direct
    } else if lower.starts_with("relay") {
        PeerConnectionKind::Relay
    } else {
        PeerConnectionKind::Unknown
    }
}

fn parse_rtt_ms(s: &str) -> Option<u32> {
    let clean = s.trim().trim_end_matches("ms").trim();
    if clean.is_empty() || clean == "-" {
        return None;
    }
    let val: f64 = clean.parse().ok()?;
    if val.is_finite() && val >= 0.0 {
        Some(val.round().min(u32::MAX as f64) as u32)
    } else {
        None
    }
}

fn parse_loss_rate(s: &str) -> Option<f32> {
    let clean = s.trim().trim_end_matches('%').trim();
    if clean.is_empty() || clean == "-" {
        return None;
    }
    let val: f32 = clean.parse().ok()?;
    val.is_finite().then_some(val)
}

/// Scans `easytier-cli peer` rows for the Scaffolding Host hostname `scaffolding-mc-server-<port>`.
pub fn find_scaffolding_host_peer(peers: &[EasyTierPeerInfo]) -> Option<DiscoveredHostEndpoint> {
    for peer in peers {
        if peer.connection_kind == PeerConnectionKind::Local {
            continue;
        }
        let Some(port_str) = peer.hostname.strip_prefix(HOST_HOSTNAME_PREFIX) else {
            continue;
        };
        let Ok(scaffolding_port) = port_str.parse::<u16>() else {
            continue;
        };
        if scaffolding_port == 0 || peer.ipv4.is_empty() {
            continue;
        }
        return Some(DiscoveredHostEndpoint {
            host_ipv4: peer.ipv4.clone(),
            scaffolding_port,
            peer_id: peer.peer_id.clone(),
            connection_kind: peer.connection_kind,
            rtt_ms: peer.rtt_ms,
        });
    }
    None
}
