use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use core_types::{SafeJsUint, unix_timestamp_ms};
use dashmap::DashSet;
use parking_lot::RwLock;
use tokio::sync::{Mutex as AsyncMutex, watch};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use super::{
    GuestSyncEndpoint, P2pRoomPhase, P2pRoomStateDto, VENDOR_STRING, merge_profiles_with_peers,
};
use crate::lan::GuestLanProxy;
use crate::scaffolding::{
    PLAYER_HEARTBEAT_INTERVAL, PROTO_BLOB_CHUNK_V1, PROTO_ROOM_MANIFEST_V1, PlayerPingPayload,
    ScaffoldingClient,
};
use crate::sync::{RoomSyncManifest, validate_room_manifest};
use crate::tunnel::{
    EasyTierDaemon, EasyTierPeerInfo, PeerConnectionKind, find_scaffolding_host_peer,
    query_easytier_peers, socks5_connect,
};

const MAX_TRANSIENT_HEARTBEAT_FAILURES: u32 = 5;

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_guest_monitor_loop(
    state_tx: watch::Sender<P2pRoomStateDto>,
    daemon_slot: Arc<AsyncMutex<Option<EasyTierDaemon>>>,
    cli_path: Option<PathBuf>,
    rpc_port: u16,
    socks5_addr: SocketAddr,
    guest_name: String,
    machine_id: String,
    active_proxy_ports: Arc<DashSet<u16>>,
    guest_proxy: Arc<AsyncMutex<Option<GuestLanProxy>>>,
    cached_manifest: Arc<RwLock<Option<RoomSyncManifest>>>,
    guest_sync_endpoint: Arc<RwLock<Option<GuestSyncEndpoint>>>,
    cancel: CancellationToken,
) {
    const FAST_DISCOVERY_LADDER_MS: &[u64] = &[150, 250, 400, 650, 900];
    let mut ladder_step = 0usize;

    let mut negotiated_host: Option<(String, u16)> = None;
    let mut persistent_client: Option<ScaffoldingClient<tokio::net::TcpStream>> = None;
    let mut protocol_negotiated = false;
    let mut current_forwarded_host_port: Option<u16> = None;
    let mut peer_supports_sync = false;
    let mut consecutive_poll_failures = 0u32;
    let mut last_heartbeat = tokio::time::Instant::now() - PLAYER_HEARTBEAT_INTERVAL;

    loop {
        if ladder_step > 0 {
            let delay_ms = if protocol_negotiated {
                1500
            } else {
                FAST_DISCOVERY_LADDER_MS
                    .get(ladder_step.saturating_sub(1))
                    .copied()
                    .unwrap_or(1000)
            };
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_millis(delay_ms)) => {}
            }
        }
        ladder_step = ladder_step.saturating_add(1);

        if cancel.is_cancelled() {
            break;
        }

        // 1. Real-time sidecar health check: surface unexpected easytier-core crash immediately!
        let unexpected_exit = {
            let mut dguard = daemon_slot.lock().await;
            dguard.as_mut().and_then(|d| d.try_exit_status())
        };
        if let Some(status) = unexpected_exit
            && !cancel.is_cancelled()
        {
            warn!(%status, "Guest EasyTier sidecar exited unexpectedly");
            if let Some(old) = guest_proxy.lock().await.take() {
                old.shutdown();
            }
            let mut err_state = state_tx.borrow().clone();
            err_state.phase = P2pRoomPhase::Error;
            err_state.guest_local_port = None;
            err_state.guest_local_address = None;
            err_state.error_message = Some(format!(
                "联机内核进程已意外退出（{status}），请退出房间后重新加入。"
            ));
            err_state.updated_at_ms = SafeJsUint::new_saturating(unix_timestamp_ms());
            state_tx.send_replace(err_state);
            break;
        }

        let peers: Vec<EasyTierPeerInfo> = match cli_path.as_deref() {
            Some(cli) => query_easytier_peers(cli, rpc_port)
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };

        let local_peer = peers
            .iter()
            .find(|p| p.connection_kind == PeerConnectionKind::Local);
        let local_easytier_id = local_peer
            .map(|p| p.peer_id.clone())
            .filter(|s| !s.is_empty());

        let Some(host_ep) = find_scaffolding_host_peer(&peers) else {
            let mut next = state_tx.borrow().clone();
            if let Some(lp) = local_peer {
                if !lp.ipv4.is_empty() {
                    next.local_virtual_ipv4 = Some(lp.ipv4.clone());
                }
                if !lp.nat_type.is_empty() {
                    next.local_nat_type = Some(lp.nat_type.clone());
                }
            }
            next.updated_at_ms = SafeJsUint::new_saturating(unix_timestamp_ms());
            state_tx.send_replace(next);
            continue;
        };

        let endpoint_changed = negotiated_host
            .as_ref()
            .is_none_or(|(ip, port)| ip != &host_ep.host_ipv4 || *port != host_ep.scaffolding_port);
        if endpoint_changed {
            protocol_negotiated = false;
            persistent_client = None;
        }

        if endpoint_changed
            || !protocol_negotiated
            || last_heartbeat.elapsed() >= Duration::from_secs(3)
        {
            if persistent_client.is_none()
                && let Ok(stream) =
                    socks5_connect(socks5_addr, &host_ep.host_ipv4, host_ep.scaffolding_port).await
            {
                persistent_client = Some(ScaffoldingClient::new(stream));
            }

            if let Some(mut client) = persistent_client.take() {
                let mut keep_alive = true;
                if endpoint_changed || !protocol_negotiated {
                    let _ = client.ping(b"mc-ping").await;
                    match client.negotiate_protocols().await {
                        Ok(exts) => {
                            protocol_negotiated = true;
                            peer_supports_sync = exts.iter().any(|e| e == PROTO_ROOM_MANIFEST_V1)
                                && exts.iter().any(|e| e == PROTO_BLOB_CHUNK_V1);
                            if peer_supports_sync {
                                *guest_sync_endpoint.write() = Some(GuestSyncEndpoint {
                                    socks5_addr,
                                    host_ipv4: host_ep.host_ipv4.clone(),
                                    scaffolding_port: host_ep.scaffolding_port,
                                });
                                if let Ok(raw) = client.fetch_room_manifest_raw().await
                                    && let Ok(manifest) =
                                        serde_json::from_slice::<RoomSyncManifest>(&raw)
                                    && validate_room_manifest(&manifest).is_ok()
                                {
                                    *cached_manifest.write() = Some(manifest);
                                }
                            } else {
                                *guest_sync_endpoint.write() = None;
                                *cached_manifest.write() = None;
                            }
                            negotiated_host =
                                Some((host_ep.host_ipv4.clone(), host_ep.scaffolding_port));
                        }
                        Err(err) => {
                            keep_alive = false;
                            debug!(error = %err, "Transient Scaffolding protocol negotiation failure; will retry");
                        }
                    }
                }

                if keep_alive
                    && client
                        .send_player_ping(&PlayerPingPayload {
                            name: guest_name.clone(),
                            machine_id: machine_id.clone(),
                            easytier_id: local_easytier_id.clone(),
                            vendor: VENDOR_STRING.to_string(),
                        })
                        .await
                        .is_err()
                {
                    keep_alive = false;
                }
                last_heartbeat = tokio::time::Instant::now();

                let profiles = if keep_alive {
                    match client.get_player_profiles().await {
                        Ok(p) => p,
                        Err(_) => {
                            keep_alive = false;
                            Vec::new()
                        }
                    }
                } else {
                    Vec::new()
                };
                let host_display = profiles
                    .iter()
                    .find(|p| p.kind.eq_ignore_ascii_case("HOST"))
                    .map(|p| p.name.clone())
                    .or_else(|| state_tx.borrow().host_name.clone())
                    .unwrap_or_else(|| "房主".to_string());

                // Strictly distinguish `Ok(None)` (Host explicitly closed/hasn't opened LAN: status 32)
                // from `Err(_)` (transient heartbeat timeout): NEVER tear down an active GuestLanProxy
                // on a transient timeout while the player is inside Minecraft!
                let resolved_host_port = if keep_alive {
                    match client.get_server_port().await {
                        Ok(authoritative_port) => {
                            consecutive_poll_failures = 0;
                            if authoritative_port != current_forwarded_host_port {
                                let mut proxy_guard = guest_proxy.lock().await;
                                if let Some(old) = proxy_guard.take() {
                                    old.shutdown();
                                }
                                if let Some(target_port) = authoritative_port {
                                    let motd = format!("MorphCraft · {host_display}");
                                    match GuestLanProxy::start(
                                        target_port,
                                        socks5_addr,
                                        host_ep.host_ipv4.clone(),
                                        target_port,
                                        motd,
                                        active_proxy_ports.clone(),
                                    )
                                    .await
                                    {
                                        Ok(new_proxy) => {
                                            *proxy_guard = Some(new_proxy);
                                            current_forwarded_host_port = Some(target_port);
                                        }
                                        Err(err) => {
                                            warn!(error = %err, "Failed to bind Guest local LAN proxy");
                                            current_forwarded_host_port = None;
                                        }
                                    }
                                } else {
                                    current_forwarded_host_port = None;
                                }
                            }
                            authoritative_port
                        }
                        Err(err) => {
                            keep_alive = false;
                            consecutive_poll_failures = consecutive_poll_failures.saturating_add(1);
                            debug!(
                                error = %err,
                                consecutive_poll_failures,
                                "Transient get_server_port timeout; keeping existing GuestLanProxy alive"
                            );
                            current_forwarded_host_port
                        }
                    }
                } else {
                    consecutive_poll_failures = consecutive_poll_failures.saturating_add(1);
                    current_forwarded_host_port
                };

                if keep_alive {
                    persistent_client = Some(client);
                }

                let local_port = guest_proxy.lock().await.as_ref().map(|p| p.local_port());
                let manifest_name = cached_manifest
                    .read()
                    .as_ref()
                    .map(|m| m.instance_name.clone());

                let mut next = state_tx.borrow().clone();
                next.host_name = Some(host_display);
                next.host_instance_name = manifest_name;
                next.peer_supports_sync = peer_supports_sync;
                next.sync_enabled = peer_supports_sync;
                next.host_lan_port = resolved_host_port;
                next.guest_local_port = local_port;
                next.guest_local_address = local_port.map(|p| format!("127.0.0.1:{p}"));
                next.connection_kind = host_ep.connection_kind;
                next.host_rtt_ms = host_ep.rtt_ms;
                if let Some(lp) = local_peer {
                    if !lp.ipv4.is_empty() {
                        next.local_virtual_ipv4 = Some(lp.ipv4.clone());
                    }
                    if !lp.nat_type.is_empty() {
                        next.local_nat_type = Some(lp.nat_type.clone());
                    }
                }
                next.phase = if local_port.is_some() {
                    P2pRoomPhase::GuestReady
                } else {
                    P2pRoomPhase::GuestWaitingHostLan
                };
                if !profiles.is_empty() {
                    next.players = merge_profiles_with_peers(&profiles, &peers, &machine_id);
                }
                next.error_message =
                    if consecutive_poll_failures >= MAX_TRANSIENT_HEARTBEAT_FAILURES {
                        Some("与房主控制通道心跳超时，正在后台重试...".to_string())
                    } else {
                        None
                    };
                next.updated_at_ms = SafeJsUint::new_saturating(unix_timestamp_ms());
                state_tx.send_replace(next);
            } else {
                if negotiated_host.is_some() {
                    consecutive_poll_failures = consecutive_poll_failures.saturating_add(1);
                }
                debug!(
                    consecutive_poll_failures,
                    "Guest Scaffolding poll over SOCKS5 not ready or timed out"
                );
                if consecutive_poll_failures >= MAX_TRANSIENT_HEARTBEAT_FAILURES {
                    let mut next = state_tx.borrow().clone();
                    next.error_message =
                        Some("与房主虚拟通道连接不稳定，正在自动重连...".to_string());
                    next.updated_at_ms = SafeJsUint::new_saturating(unix_timestamp_ms());
                    state_tx.send_replace(next);
                }
            }
        }
    }
}
