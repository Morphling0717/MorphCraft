use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use core_types::{SafeJsUint, unix_timestamp_ms};
use parking_lot::RwLock;
use tokio::sync::{Mutex as AsyncMutex, watch};
use tokio_util::sync::CancellationToken;
use tracing::warn;

use super::{P2pRoomPhase, P2pRoomStateDto, merge_profiles_with_peers};
use crate::lan::DetectedLanWorld;
use crate::scaffolding::ScaffoldingServerState;
use crate::tunnel::{
    EasyTierDaemon, EasyTierPeerInfo, HostMcGate, PeerConnectionKind, query_easytier_peers,
};

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_host_monitor_loop(
    state_tx: watch::Sender<P2pRoomStateDto>,
    mut lan_rx: watch::Receiver<Option<DetectedLanWorld>>,
    detected_cache: Arc<RwLock<Option<DetectedLanWorld>>>,
    manual_port_atomic: Arc<AtomicU16>,
    mc_gate: Arc<HostMcGate>,
    scaf_state: Arc<ScaffoldingServerState>,
    daemon_slot: Arc<AsyncMutex<Option<EasyTierDaemon>>>,
    cli_path: Option<PathBuf>,
    rpc_port: u16,
    self_machine_id: String,
    cancel: CancellationToken,
) {
    let mut poll_tick = tokio::time::interval(Duration::from_secs(2));
    poll_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            changed = lan_rx.changed() => {
                if changed.is_err() {
                    // Detector stopped; rely on manual port if set
                }
            }
            _ = poll_tick.tick() => {}
        }

        if cancel.is_cancelled() {
            break;
        }

        // Real-time sidecar health check: surface unexpected easytier-core crash immediately!
        let unexpected_exit = {
            let mut dguard = daemon_slot.lock().await;
            dguard.as_mut().and_then(|d| d.try_exit_status())
        };
        if let Some(status) = unexpected_exit
            && !cancel.is_cancelled()
        {
            warn!(%status, "Host EasyTier sidecar exited unexpectedly");
            mc_gate.set_target_mc_port(None);
            scaf_state.set_mc_lan_active_port(None);
            let mut err_state = state_tx.borrow().clone();
            err_state.phase = P2pRoomPhase::Error;
            err_state.error_message = Some(format!(
                "联机内核进程已意外退出（{status}），请退出房间后重新创建。"
            ));
            err_state.updated_at_ms = SafeJsUint::new_saturating(unix_timestamp_ms());
            state_tx.send_replace(err_state);
            break;
        }

        let detected = lan_rx.borrow().clone();
        *detected_cache.write() = detected.clone();
        let manual_raw = manual_port_atomic.load(Ordering::Acquire);
        let manual = (manual_raw > 0).then_some(manual_raw);
        let effective_port = manual.or_else(|| detected.as_ref().map(|d| d.port));

        mc_gate.set_target_mc_port(effective_port);
        scaf_state.set_mc_lan_active_port(effective_port);

        let peers: Vec<EasyTierPeerInfo> = match cli_path.as_deref() {
            Some(cli) => query_easytier_peers(cli, rpc_port)
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };

        let local_peer = peers
            .iter()
            .find(|p| p.connection_kind == PeerConnectionKind::Local);
        if let Some(lp) = local_peer
            && !lp.peer_id.is_empty()
        {
            scaf_state.set_host_easytier_id(Some(lp.peer_id.clone()));
        }

        let profiles = scaf_state.prune_and_list_profiles();
        let players = merge_profiles_with_peers(&profiles, &peers, &self_machine_id);

        let mut next = state_tx.borrow().clone();
        next.host_manual_port = manual;
        next.host_lan_port = effective_port;
        next.host_lan_motd = detected.map(|d| d.motd);
        next.phase = if effective_port.is_some() {
            P2pRoomPhase::HostReady
        } else {
            P2pRoomPhase::HostWaitingLan
        };
        if let Some(lp) = local_peer {
            if !lp.ipv4.is_empty() {
                next.local_virtual_ipv4 = Some(lp.ipv4.clone());
            }
            if !lp.nat_type.is_empty() {
                next.local_nat_type = Some(lp.nat_type.clone());
            }
        }
        next.players = players;
        next.error_message = None;
        next.updated_at_ms = SafeJsUint::new_saturating(unix_timestamp_ms());
        state_tx.send_replace(next);
    }
}
