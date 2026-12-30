use std::net::SocketAddr;

use core_types::{AppResult, SafeJsUint, unix_timestamp_ms};
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::net::TcpStream;
use tokio::sync::Mutex as AsyncMutex;

use crate::scaffolding::{BlobChunkRequest, ScaffoldingClient, ScaffoldingPlayerProfile};
use crate::sync::{BoxChunkFuture, P2pChunkFetcher};
use crate::tunnel::{EasyTierPeerInfo, PeerConnectionKind, socks5_connect};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum P2pRoomPhase {
    Idle,
    PreparingRuntime,
    Starting,
    HostWaitingLan,
    HostReady,
    GuestDiscovering,
    GuestWaitingHostLan,
    GuestReady,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum P2pRoomRole {
    None,
    Host,
    Guest,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct P2pRoomPlayerDto {
    pub name: String,
    pub machine_id: String,
    pub vendor: String,
    pub role: P2pRoomRole,
    pub is_self: bool,
    pub connection_kind: PeerConnectionKind,
    pub rtt_ms: Option<u32>,
    pub loss_rate_percent: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct P2pRoomStateDto {
    pub phase: P2pRoomPhase,
    pub role: P2pRoomRole,
    pub room_code: Option<String>,
    pub host_name: Option<String>,
    pub host_instance_id: Option<String>,
    pub host_instance_name: Option<String>,
    pub sync_enabled: bool,
    pub peer_supports_sync: bool,
    pub host_lan_port: Option<u16>,
    pub host_lan_motd: Option<String>,
    pub host_manual_port: Option<u16>,
    pub guest_local_port: Option<u16>,
    pub guest_local_address: Option<String>,
    pub local_virtual_ipv4: Option<String>,
    pub local_nat_type: Option<String>,
    pub connection_kind: PeerConnectionKind,
    pub host_rtt_ms: Option<u32>,
    pub players: Vec<P2pRoomPlayerDto>,
    pub error_message: Option<String>,
    pub updated_at_ms: SafeJsUint,
}

impl Default for P2pRoomStateDto {
    fn default() -> Self {
        Self::idle()
    }
}

impl P2pRoomStateDto {
    pub fn idle() -> Self {
        Self {
            phase: P2pRoomPhase::Idle,
            role: P2pRoomRole::None,
            room_code: None,
            host_name: None,
            host_instance_id: None,
            host_instance_name: None,
            sync_enabled: false,
            peer_supports_sync: false,
            host_lan_port: None,
            host_lan_motd: None,
            host_manual_port: None,
            guest_local_port: None,
            guest_local_address: None,
            local_virtual_ipv4: None,
            local_nat_type: None,
            connection_kind: PeerConnectionKind::Unknown,
            host_rtt_ms: None,
            players: Vec::new(),
            error_message: None,
            updated_at_ms: SafeJsUint::new_saturating(unix_timestamp_ms()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreateHostRoomReq {
    pub instance_id: Option<String>,
    pub share_environment: bool,
    pub host_display_name: Option<String>,
    pub manual_port: Option<u16>,
}

pub(super) struct GuestSyncEndpoint {
    pub(super) socks5_addr: SocketAddr,
    pub(super) host_ipv4: String,
    pub(super) scaffolding_port: u16,
}

/// Persistent SOCKS5 Scaffolding chunk fetcher with 1-shot transparent reconnect.
pub(super) struct Socks5ChunkFetcher {
    endpoint: GuestSyncEndpoint,
    client: AsyncMutex<Option<ScaffoldingClient<TcpStream>>>,
}

impl Socks5ChunkFetcher {
    pub(super) fn new(endpoint: GuestSyncEndpoint) -> Self {
        Self {
            endpoint,
            client: AsyncMutex::new(None),
        }
    }

    async fn fetch_inner(&self, req: BlobChunkRequest) -> AppResult<Vec<u8>> {
        let mut guard = self.client.lock().await;
        if let Some(ref mut client) = *guard {
            match client.fetch_blob_chunk(&req).await {
                Ok(bytes) => return Ok(bytes),
                Err(_) => {
                    *guard = None;
                }
            }
        }
        let stream = socks5_connect(
            self.endpoint.socks5_addr,
            &self.endpoint.host_ipv4,
            self.endpoint.scaffolding_port,
        )
        .await?;
        let mut client = ScaffoldingClient::new(stream);
        let bytes = client.fetch_blob_chunk(&req).await?;
        *guard = Some(client);
        Ok(bytes)
    }
}

impl P2pChunkFetcher for Socks5ChunkFetcher {
    fn fetch_chunk<'a>(&'a self, req: BlobChunkRequest) -> BoxChunkFuture<'a> {
        Box::pin(async move { self.fetch_inner(req).await })
    }
}

pub(super) fn merge_profiles_with_peers(
    profiles: &[ScaffoldingPlayerProfile],
    peers: &[EasyTierPeerInfo],
    self_machine_id: &str,
) -> Vec<P2pRoomPlayerDto> {
    profiles
        .iter()
        .map(|prof| {
            let is_self = !self_machine_id.is_empty() && prof.machine_id == self_machine_id;
            let role = if prof.kind.eq_ignore_ascii_case("HOST") {
                P2pRoomRole::Host
            } else {
                P2pRoomRole::Guest
            };
            let matched_peer = prof
                .easytier_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .and_then(|id| peers.iter().find(|p| p.peer_id == id))
                .or_else(|| {
                    if role == P2pRoomRole::Host {
                        peers
                            .iter()
                            .find(|p| p.hostname.starts_with(crate::tunnel::HOST_HOSTNAME_PREFIX))
                    } else {
                        None
                    }
                });
            let (connection_kind, rtt_ms, loss_rate_percent) = if is_self {
                (PeerConnectionKind::Local, None, None)
            } else if let Some(peer) = matched_peer {
                (peer.connection_kind, peer.rtt_ms, peer.loss_rate_percent)
            } else {
                (PeerConnectionKind::Unknown, None, None)
            };

            P2pRoomPlayerDto {
                name: prof.name.clone(),
                machine_id: prof.machine_id.clone(),
                vendor: prof.vendor.clone(),
                role,
                is_self,
                connection_kind,
                rtt_ms,
                loss_rate_percent,
            }
        })
        .collect()
}
