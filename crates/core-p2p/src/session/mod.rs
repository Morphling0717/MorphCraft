//! Global single-active-room `P2pRoomManager` orchestrator bridging `EasyTier (no-tun)`,
//! `Scaffolding-MC`, multi-NIC LAN detection/injection, and 3-tier differential environment sync.

mod guest_loop;
mod host_loop;
mod types;

use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};

use core_db::Database;
use core_net::NetClient;
use core_types::{
    AppError, AppResult, InstanceLockManager, ResolvedAppPaths, SafeJsUint, TaskNode,
    unix_timestamp_ms,
};
use dashmap::DashSet;
use parking_lot::RwLock;
use tokio::sync::{Mutex as AsyncMutex, watch};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use uuid::Uuid;

use self::guest_loop::run_guest_monitor_loop;
use self::host_loop::run_host_monitor_loop;
pub use self::types::{
    CreateHostRoomReq, P2pRoomPhase, P2pRoomPlayerDto, P2pRoomRole, P2pRoomStateDto,
};
use self::types::{GuestSyncEndpoint, Socks5ChunkFetcher, merge_profiles_with_peers};
use crate::lan::{DetectedLanWorld, GuestLanProxy, spawn_lan_detector};
use crate::nodes::collect_bootstrap_nodes;
use crate::room_code::{
    ParsedRoomCode, generate_room_code, parse_room_code, redact_room_code_for_log,
};
use crate::runtime::{
    P2pRuntimeStatusDto, cleanup_stale_orphaned_daemons, get_runtime_status,
    prepare_easytier_runtime, resolve_ready_binaries,
};
use crate::scaffolding::{
    ScaffoldingClient, ScaffoldingPlayerProfile, ScaffoldingServer, ScaffoldingServerState,
};
use crate::sync::{
    ExecuteP2pSyncReq, HostFileSyncProvider, P2pSyncPreviewDto, P2pSyncResultDto, RoomSyncManifest,
    build_host_room_manifest, execute_p2p_environment_sync, preview_p2p_environment_sync,
    validate_room_manifest,
};
use crate::tunnel::{
    EasyTierDaemon, EasyTierRoleConfig, HostMcGate, PeerConnectionKind,
    allocate_ephemeral_local_port, socks5_connect,
};

const P2P_MACHINE_ID_KEY: &str = "p2p_machine_id";
pub(super) const VENDOR_STRING: &str = concat!("MorphCraft ", env!("CARGO_PKG_VERSION"));

struct ActiveRoomHandle {
    cancel: CancellationToken,
    daemon: Arc<AsyncMutex<Option<EasyTierDaemon>>>,
    _host_mc_gate: Option<Arc<HostMcGate>>,
    _scaffolding_server: Option<ScaffoldingServer>,
    guest_proxy: Arc<AsyncMutex<Option<GuestLanProxy>>>,
}

/// Process-wide P2P multiplayer room coordinator (strictly one active room at a time).
pub struct P2pRoomManager {
    paths: ResolvedAppPaths,
    state_tx: watch::Sender<P2pRoomStateDto>,
    _state_rx: watch::Receiver<P2pRoomStateDto>,
    /// Serializes `create_host_room`, `join_guest_room`, and `leave_room` end-to-end.
    lifecycle_lock: AsyncMutex<()>,
    active_room: AsyncMutex<Option<ActiveRoomHandle>>,
    active_proxy_ports: Arc<DashSet<u16>>,
    manual_host_port: Arc<AtomicU16>,
    detected_host_lan: Arc<RwLock<Option<DetectedLanWorld>>>,
    active_host_gate: RwLock<Option<Arc<HostMcGate>>>,
    active_scaffolding_state: RwLock<Option<Arc<ScaffoldingServerState>>>,
    cached_guest_manifest: Arc<RwLock<Option<RoomSyncManifest>>>,
    guest_sync_endpoint: Arc<RwLock<Option<GuestSyncEndpoint>>>,
    live_cancel: parking_lot::Mutex<Option<CancellationToken>>,
}

impl P2pRoomManager {
    pub fn new(paths: ResolvedAppPaths) -> Self {
        let (state_tx, state_rx) = watch::channel(P2pRoomStateDto::idle());
        Self {
            paths,
            state_tx,
            _state_rx: state_rx,
            lifecycle_lock: AsyncMutex::new(()),
            active_room: AsyncMutex::new(None),
            active_proxy_ports: Arc::new(DashSet::new()),
            manual_host_port: Arc::new(AtomicU16::new(0)),
            detected_host_lan: Arc::new(RwLock::new(None)),
            active_host_gate: RwLock::new(None),
            active_scaffolding_state: RwLock::new(None),
            cached_guest_manifest: Arc::new(RwLock::new(None)),
            guest_sync_endpoint: Arc::new(RwLock::new(None)),
            live_cancel: parking_lot::Mutex::new(None),
        }
    }

    pub fn cleanup_stale_orphaned_daemons(&self) -> u32 {
        cleanup_stale_orphaned_daemons(&self.paths)
    }

    pub fn get_state(&self) -> P2pRoomStateDto {
        self.state_tx.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<P2pRoomStateDto> {
        self.state_tx.subscribe()
    }

    fn publish_state(&self, mut state: P2pRoomStateDto) {
        state.updated_at_ms = SafeJsUint::new_saturating(unix_timestamp_ms());
        self.state_tx.send_replace(state);
    }

    async fn ensure_machine_id(&self, db: &Database) -> String {
        if let Ok(Some(id)) = db.get_setting::<String>(P2P_MACHINE_ID_KEY).await
            && !id.trim().is_empty()
        {
            return id;
        }
        let fresh = Uuid::now_v7().simple().to_string();
        let _ = db.set_setting(P2P_MACHINE_ID_KEY, &fresh).await;
        fresh
    }

    pub async fn get_runtime_status(&self, db: &Database) -> AppResult<P2pRuntimeStatusDto> {
        get_runtime_status(db, &self.paths).await
    }

    pub async fn prepare_runtime(
        &self,
        db: &Database,
        net: &NetClient,
        task: Option<&TaskNode>,
    ) -> AppResult<P2pRuntimeStatusDto> {
        prepare_easytier_runtime(db, &self.paths, net, task).await
    }

    pub async fn create_host_room(
        &self,
        db: &Database,
        net: &NetClient,
        req: CreateHostRoomReq,
        prepare_task: Option<&TaskNode>,
    ) -> AppResult<P2pRoomStateDto> {
        let nodes = collect_bootstrap_nodes(db, net, false).await;
        let peer_urls: Vec<String> = nodes.into_iter().map(|n| n.url).collect();
        self.create_host_room_with_peers(db, net, req, peer_urls, prepare_task)
            .await
    }

    pub async fn create_host_room_with_peers(
        &self,
        db: &Database,
        net: &NetClient,
        req: CreateHostRoomReq,
        peer_urls: Vec<String>,
        prepare_task: Option<&TaskNode>,
    ) -> AppResult<P2pRoomStateDto> {
        let _lifecycle = self.lifecycle_lock.lock().await;
        self.leave_room_locked().await;

        let mut st = P2pRoomStateDto::idle();
        st.phase = P2pRoomPhase::PreparingRuntime;
        st.role = P2pRoomRole::Host;
        self.publish_state(st);

        let setup_res: AppResult<P2pRoomStateDto> = async {
            prepare_easytier_runtime(db, &self.paths, net, prepare_task).await?;
            let binaries = resolve_ready_binaries(db, &self.paths).await?;

            let host_name = req
                .host_display_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("房主")
                .to_string();
            let machine_id = self.ensure_machine_id(db).await;

            let mc_gate = Arc::new(HostMcGate::start().await?);
            if let Some(p) = req.manual_port.filter(|&p| p > 0) {
                self.manual_host_port.store(p, Ordering::Release);
                mc_gate.set_target_mc_port(Some(p));
            } else {
                self.manual_host_port.store(0, Ordering::Release);
            }

            let host_profile = ScaffoldingPlayerProfile {
                name: host_name.clone(),
                machine_id: machine_id.clone(),
                vendor: VENDOR_STRING.to_string(),
                kind: "HOST".to_string(),
                easytier_id: None,
            };
            let scaf_state = Arc::new(ScaffoldingServerState::new(
                host_profile,
                mc_gate.gate_port(),
            ));
            scaf_state.set_mc_lan_active_port(mc_gate.target_mc_port());

            let mut host_instance_name: Option<String> = None;
            let mut sync_enabled = false;
            if let Some(ref inst_id) = req.instance_id {
                if let Ok(Some(inst)) = db.get_instance(inst_id).await {
                    host_instance_name = Some(inst.name);
                }
                if req.share_environment {
                    match build_host_room_manifest(db, &self.paths, inst_id).await {
                        Ok((manifest, allowlist, game_dir)) => {
                            let provider = HostFileSyncProvider::new(
                                manifest,
                                allowlist,
                                &game_dir,
                                &self.paths,
                            )?;
                            scaf_state.set_sync_provider(Some(Arc::new(provider)));
                            sync_enabled = true;
                        }
                        Err(err) => {
                            warn!(error = %err, "Failed to build room manifest; continuing as cross-launcher LAN room");
                        }
                    }
                }
            }

            let scaf_server = ScaffoldingServer::start(scaf_state.clone()).await?;
            let room_code = generate_room_code();

            let daemon = EasyTierDaemon::spawn(
                &self.paths,
                &binaries,
                &room_code,
                EasyTierRoleConfig::Host {
                    scaffolding_port: scaf_server.port(),
                    mc_gate_port: mc_gate.gate_port(),
                },
                &peer_urls,
            )
            .await?;

            let rpc_port = daemon.rpc_port();
            let cli_path = daemon.cli_path().map(ToOwned::to_owned);
            let daemon_slot = Arc::new(AsyncMutex::new(Some(daemon)));
            let cancel = CancellationToken::new();

            let lan_rx = spawn_lan_detector(self.active_proxy_ports.clone(), cancel.clone());
            *self.detected_host_lan.write() = None;
            *self.active_host_gate.write() = Some(mc_gate.clone());
            *self.active_scaffolding_state.write() = Some(scaf_state.clone());
            *self.live_cancel.lock() = Some(cancel.clone());

            let initial_manual = req.manual_port.filter(|&p| p > 0);
            let initial_state = P2pRoomStateDto {
                phase: if initial_manual.is_some() {
                    P2pRoomPhase::HostReady
                } else {
                    P2pRoomPhase::HostWaitingLan
                },
                role: P2pRoomRole::Host,
                room_code: Some(room_code.canonical.clone()),
                host_name: Some(host_name.clone()),
                host_instance_id: req.instance_id.clone(),
                host_instance_name: host_instance_name.clone(),
                sync_enabled,
                peer_supports_sync: sync_enabled,
                host_lan_port: initial_manual,
                host_lan_motd: None,
                host_manual_port: initial_manual,
                guest_local_port: None,
                guest_local_address: None,
                local_virtual_ipv4: Some(crate::tunnel::HOST_VIRTUAL_IPV4.to_string()),
                local_nat_type: None,
                connection_kind: PeerConnectionKind::Local,
                host_rtt_ms: None,
                players: vec![P2pRoomPlayerDto {
                    name: host_name,
                    machine_id: machine_id.clone(),
                    vendor: VENDOR_STRING.to_string(),
                    role: P2pRoomRole::Host,
                    is_self: true,
                    connection_kind: PeerConnectionKind::Local,
                    rtt_ms: None,
                    loss_rate_percent: None,
                }],
                error_message: None,
                updated_at_ms: SafeJsUint::new_saturating(unix_timestamp_ms()),
            };
            self.publish_state(initial_state.clone());

            let state_tx = self.state_tx.clone();
            let manual_port_atomic = self.manual_host_port.clone();
            let detected_cache = self.detected_host_lan.clone();
            let gate_bg = mc_gate.clone();
            let scaf_bg = scaf_state.clone();
            let daemon_bg = daemon_slot.clone();
            let cancel_bg = cancel.clone();
            tokio::spawn(async move {
                run_host_monitor_loop(
                    state_tx,
                    lan_rx,
                    detected_cache,
                    manual_port_atomic,
                    gate_bg,
                    scaf_bg,
                    daemon_bg,
                    cli_path,
                    rpc_port,
                    machine_id,
                    cancel_bg,
                )
                .await;
            });

            let mut guard = self.active_room.lock().await;
            *guard = Some(ActiveRoomHandle {
                cancel,
                daemon: daemon_slot,
                _host_mc_gate: Some(mc_gate),
                _scaffolding_server: Some(scaf_server),
                guest_proxy: Arc::new(AsyncMutex::new(None)),
            });

            info!(
                room = %redact_room_code_for_log(&room_code.canonical),
                sync_enabled,
                "Created P2P Host room"
            );
            Ok(initial_state)
        }
        .await;

        if let Err(ref err) = setup_res {
            self.publish_error(P2pRoomRole::Host, err.to_string());
        }
        setup_res
    }

    /// Sets or clears a manual local port override on the Host (e.g. dedicated server `25565`).
    pub fn set_host_manual_port(&self, port: Option<u16>) -> AppResult<P2pRoomStateDto> {
        let cur = self.get_state();
        if cur.role != P2pRoomRole::Host {
            return Err(AppError::Validation("当前未处于房主房间中。".to_string()));
        }
        let clean = port.filter(|&p| p > 0);
        self.manual_host_port
            .store(clean.unwrap_or(0), Ordering::Release);
        let detected = self.detected_host_lan.read().clone();
        let effective = clean.or_else(|| detected.as_ref().map(|d| d.port));

        if let Some(gate) = self.active_host_gate.read().clone() {
            gate.set_target_mc_port(effective);
        }
        if let Some(scaf) = self.active_scaffolding_state.read().clone() {
            scaf.set_mc_lan_active_port(effective);
        }

        let mut updated = cur;
        updated.host_manual_port = clean;
        updated.host_lan_port = effective;
        updated.host_lan_motd = detected.map(|d| d.motd);
        if updated.phase != P2pRoomPhase::Error {
            updated.phase = if effective.is_some() {
                P2pRoomPhase::HostReady
            } else {
                P2pRoomPhase::HostWaitingLan
            };
        }
        self.publish_state(updated.clone());
        Ok(updated)
    }

    pub async fn join_guest_room(
        &self,
        db: &Database,
        net: &NetClient,
        raw_room_code: &str,
        guest_display_name: Option<String>,
        prepare_task: Option<&TaskNode>,
    ) -> AppResult<P2pRoomStateDto> {
        let nodes = collect_bootstrap_nodes(db, net, false).await;
        let peer_urls: Vec<String> = nodes.into_iter().map(|n| n.url).collect();
        self.join_guest_room_with_peers(
            db,
            net,
            raw_room_code,
            guest_display_name,
            peer_urls,
            prepare_task,
        )
        .await
    }

    pub async fn join_guest_room_with_peers(
        &self,
        db: &Database,
        net: &NetClient,
        raw_room_code: &str,
        guest_display_name: Option<String>,
        peer_urls: Vec<String>,
        prepare_task: Option<&TaskNode>,
    ) -> AppResult<P2pRoomStateDto> {
        let parsed: ParsedRoomCode = parse_room_code(raw_room_code)?;
        let _lifecycle = self.lifecycle_lock.lock().await;
        self.leave_room_locked().await;

        let mut st = P2pRoomStateDto::idle();
        st.phase = P2pRoomPhase::PreparingRuntime;
        st.role = P2pRoomRole::Guest;
        st.room_code = Some(parsed.canonical.clone());
        self.publish_state(st);

        let setup_res: AppResult<P2pRoomStateDto> = async {
            prepare_easytier_runtime(db, &self.paths, net, prepare_task).await?;
            let binaries = resolve_ready_binaries(db, &self.paths).await?;

            let guest_name = guest_display_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("访客")
                .to_string();
            let machine_id = self.ensure_machine_id(db).await;

            let socks5_port = allocate_ephemeral_local_port()?;
            let daemon = EasyTierDaemon::spawn(
                &self.paths,
                &binaries,
                &parsed,
                EasyTierRoleConfig::Guest { socks5_port },
                &peer_urls,
            )
            .await?;

            let rpc_port = daemon.rpc_port();
            let socks5_addr = daemon.socks5_addr().ok_or_else(|| {
                AppError::Internal("Guest EasyTier 未分配 SOCKS5 端口".to_string())
            })?;
            let cli_path = daemon.cli_path().map(ToOwned::to_owned);
            let daemon_slot = Arc::new(AsyncMutex::new(Some(daemon)));
            let cancel = CancellationToken::new();
            let guest_proxy = Arc::new(AsyncMutex::new(None));

            *self.live_cancel.lock() = Some(cancel.clone());

            let initial_state = P2pRoomStateDto {
                phase: P2pRoomPhase::GuestDiscovering,
                role: P2pRoomRole::Guest,
                room_code: Some(parsed.canonical.clone()),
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
                players: vec![P2pRoomPlayerDto {
                    name: guest_name.clone(),
                    machine_id: machine_id.clone(),
                    vendor: VENDOR_STRING.to_string(),
                    role: P2pRoomRole::Guest,
                    is_self: true,
                    connection_kind: PeerConnectionKind::Local,
                    rtt_ms: None,
                    loss_rate_percent: None,
                }],
                error_message: None,
                updated_at_ms: SafeJsUint::new_saturating(unix_timestamp_ms()),
            };
            self.publish_state(initial_state.clone());

            let state_tx = self.state_tx.clone();
            let active_proxy_ports = self.active_proxy_ports.clone();
            let guest_proxy_bg = guest_proxy.clone();
            let cached_manifest_bg = self.cached_guest_manifest.clone();
            let guest_ep_bg = self.guest_sync_endpoint.clone();
            let daemon_bg = daemon_slot.clone();
            let cancel_bg = cancel.clone();
            tokio::spawn(async move {
                run_guest_monitor_loop(
                    state_tx,
                    daemon_bg,
                    cli_path,
                    rpc_port,
                    socks5_addr,
                    guest_name,
                    machine_id,
                    active_proxy_ports,
                    guest_proxy_bg,
                    cached_manifest_bg,
                    guest_ep_bg,
                    cancel_bg,
                )
                .await;
            });

            let mut guard = self.active_room.lock().await;
            *guard = Some(ActiveRoomHandle {
                cancel,
                daemon: daemon_slot,
                _host_mc_gate: None,
                _scaffolding_server: None,
                guest_proxy,
            });

            info!(
                room = %redact_room_code_for_log(&parsed.canonical),
                "Joining P2P Guest room"
            );
            Ok(initial_state)
        }
        .await;

        if let Err(ref err) = setup_res {
            self.publish_error(P2pRoomRole::Guest, err.to_string());
        }
        setup_res
    }

    pub async fn preview_environment_sync(
        &self,
        db: &Database,
        net: &NetClient,
        cf_api_key: Option<String>,
        target_instance_id: Option<&str>,
    ) -> AppResult<P2pSyncPreviewDto> {
        let manifest = self.get_or_fetch_guest_manifest().await?;
        preview_p2p_environment_sync(
            db,
            &self.paths,
            net,
            cf_api_key,
            &manifest,
            target_instance_id,
            false,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn execute_environment_sync(
        &self,
        db: &Database,
        net: &NetClient,
        locks: &InstanceLockManager,
        cf_api_key: Option<String>,
        req: &ExecuteP2pSyncReq,
        is_instance_running: impl Fn(&str) -> bool,
        task: Option<&Arc<TaskNode>>,
    ) -> AppResult<P2pSyncResultDto> {
        let manifest = self.get_or_fetch_guest_manifest().await?;
        let endpoint = {
            let guard = self.guest_sync_endpoint.read();
            let ep = guard.as_ref().ok_or_else(|| {
                AppError::Validation("尚未连接到支持环境同步的 MorphCraft 房主。".to_string())
            })?;
            GuestSyncEndpoint {
                socks5_addr: ep.socks5_addr,
                host_ipv4: ep.host_ipv4.clone(),
                scaffolding_port: ep.scaffolding_port,
            }
        };
        let fetcher = Arc::new(Socks5ChunkFetcher::new(endpoint));
        execute_p2p_environment_sync(
            db,
            &self.paths,
            net,
            locks,
            cf_api_key,
            &manifest,
            req,
            fetcher,
            is_instance_running,
            task,
            false,
        )
        .await
    }

    async fn get_or_fetch_guest_manifest(&self) -> AppResult<RoomSyncManifest> {
        if let Some(cached) = self.cached_guest_manifest.read().clone() {
            return Ok(cached);
        }
        let (socks5_addr, host_ipv4, scaffolding_port) = {
            let guard = self.guest_sync_endpoint.read();
            let ep = guard.as_ref().ok_or_else(|| {
                AppError::Validation(
                    "房主尚未就绪或不支持 MorphCraft 环境同步（跨启动器房间可直接启动游戏进服）。"
                        .to_string(),
                )
            })?;
            (ep.socks5_addr, ep.host_ipv4.clone(), ep.scaffolding_port)
        };
        let stream = socks5_connect(socks5_addr, &host_ipv4, scaffolding_port).await?;
        let mut client = ScaffoldingClient::new(stream);
        let raw = client.fetch_room_manifest_raw().await?;
        let manifest: RoomSyncManifest = serde_json::from_slice(&raw)?;
        validate_room_manifest(&manifest)?;
        *self.cached_guest_manifest.write() = Some(manifest.clone());
        Ok(manifest)
    }

    pub async fn leave_room(&self) {
        let _lifecycle = self.lifecycle_lock.lock().await;
        self.leave_room_locked().await;
    }

    async fn leave_room_locked(&self) {
        if let Some(tok) = self.live_cancel.lock().take() {
            tok.cancel();
        }
        let handle = self.active_room.lock().await.take();
        if let Some(h) = handle {
            h.cancel.cancel();
            if let Some(proxy) = h.guest_proxy.lock().await.take() {
                proxy.shutdown();
            }
            if let Some(daemon) = h.daemon.lock().await.take() {
                daemon.shutdown().await;
            }
        }
        *self.detected_host_lan.write() = None;
        *self.active_host_gate.write() = None;
        *self.active_scaffolding_state.write() = None;
        *self.cached_guest_manifest.write() = None;
        *self.guest_sync_endpoint.write() = None;
        self.manual_host_port.store(0, Ordering::Release);
        self.publish_state(P2pRoomStateDto::idle());
    }

    /// Synchronous shutdown hook invoked on `tauri::RunEvent::Exit`.
    pub fn shutdown_blocking(&self) {
        if let Some(tok) = self.live_cancel.lock().take() {
            tok.cancel();
        }
        if let Ok(mut guard) = self.active_room.try_lock()
            && let Some(h) = guard.take()
        {
            h.cancel.cancel();
            if let Ok(mut dguard) = h.daemon.try_lock()
                && let Some(mut daemon) = dguard.take()
            {
                daemon.shutdown_blocking_cleanup();
            }
        }
        let _ = cleanup_stale_orphaned_daemons(&self.paths);
    }

    fn publish_error(&self, role: P2pRoomRole, message: String) {
        let mut st = self.get_state();
        st.role = role;
        st.phase = P2pRoomPhase::Error;
        st.error_message = Some(message);
        self.publish_state(st);
    }
}
