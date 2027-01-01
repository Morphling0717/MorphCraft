use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::time::{Duration, Instant};

use core_types::{AppError, AppResult};
use parking_lot::RwLock;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;
use tracing::debug;

use super::{
    BlobChunkRequest, FRAME_IO_TIMEOUT, HostSyncProvider, KIND_PING, KIND_PLAYER_EASYTIER_ID,
    KIND_PLAYER_PING, KIND_PLAYER_PROFILES_LIST, KIND_PROTOCOLS, KIND_SERVER_PORT,
    MAX_BLOB_CHUNK_BYTES, PLAYER_RECONNECT_GRACE, PROTO_BLOB_CHUNK_V1, PROTO_ROOM_MANIFEST_V1,
    PlayerPingPayload, STATUS_BAD_REQUEST, STATUS_INTERNAL_ERROR, STATUS_OK,
    STATUS_SERVER_PORT_NOT_READY, STATUS_UNSUPPORTED, ScaffoldingPlayerProfile, read_request_frame,
    truncate_chars, write_response_frame,
};

const MAX_SCAFFOLDING_CONNS: usize = 64;
const MAX_TRACKED_GUESTS: usize = 64;

#[derive(Debug, Clone)]
struct LiveGuestEntry {
    profile: ScaffoldingPlayerProfile,
    last_seen: Instant,
}

pub struct ScaffoldingServerState {
    host_profile: RwLock<ScaffoldingPlayerProfile>,
    mc_gate_port: u16,
    /// Live target MC LAN port (`0` = LAN not opened yet -> `c:server_port` returns `status = 32`).
    mc_lan_active_port: AtomicU16,
    guests: RwLock<HashMap<String, LiveGuestEntry>>,
    sync_provider: RwLock<Option<Arc<dyn HostSyncProvider>>>,
    manifest_building: AtomicBool,
    manifest_ready_notify: Notify,
    grace_period: Duration,
}

impl ScaffoldingServerState {
    pub fn new(host_profile: ScaffoldingPlayerProfile, mc_gate_port: u16) -> Self {
        Self {
            host_profile: RwLock::new(host_profile),
            mc_gate_port,
            mc_lan_active_port: AtomicU16::new(0),
            guests: RwLock::new(HashMap::new()),
            sync_provider: RwLock::new(None),
            manifest_building: AtomicBool::new(false),
            manifest_ready_notify: Notify::new(),
            grace_period: PLAYER_RECONNECT_GRACE,
        }
    }

    pub fn with_grace_period(mut self, grace: Duration) -> Self {
        self.grace_period = grace;
        self
    }

    pub fn set_host_easytier_id(&self, easytier_id: Option<String>) {
        self.host_profile.write().easytier_id = easytier_id;
    }

    pub fn set_mc_lan_active_port(&self, port: Option<u16>) {
        self.mc_lan_active_port
            .store(port.unwrap_or(0), Ordering::Release);
    }

    pub fn set_sync_provider(&self, provider: Option<Arc<dyn HostSyncProvider>>) {
        *self.sync_provider.write() = provider;
        self.manifest_building.store(false, Ordering::Release);
        self.manifest_ready_notify.notify_waiters();
    }

    pub fn set_manifest_building(&self, building: bool) {
        self.manifest_building.store(building, Ordering::Release);
        if !building {
            self.manifest_ready_notify.notify_waiters();
        }
    }

    pub fn has_sync_provider(&self) -> bool {
        self.sync_provider.read().is_some() || self.manifest_building.load(Ordering::Acquire)
    }

    pub fn supported_extensions(&self) -> Vec<&'static str> {
        if self.has_sync_provider() {
            vec![PROTO_ROOM_MANIFEST_V1, PROTO_BLOB_CHUNK_V1]
        } else {
            Vec::new()
        }
    }

    pub fn upsert_guest_ping(&self, ping: PlayerPingPayload) {
        let now = Instant::now();
        let grace = self.grace_period;
        let clean_name = truncate_chars(&ping.name, 64);
        if clean_name.is_empty() {
            return;
        }
        let clean_mid = truncate_chars(&ping.machine_id, 128);
        let host_mid = self.host_profile.read().machine_id.clone();
        if !host_mid.is_empty() && clean_mid == host_mid {
            return;
        }
        let key = if clean_mid.is_empty() {
            clean_name.clone()
        } else {
            clean_mid.clone()
        };
        let profile = ScaffoldingPlayerProfile {
            name: clean_name,
            machine_id: clean_mid,
            vendor: truncate_chars(&ping.vendor, 128),
            kind: "GUEST".to_string(),
            easytier_id: ping
                .easytier_id
                .as_deref()
                .map(|s| truncate_chars(s, 64))
                .filter(|s| !s.is_empty()),
        };
        let mut guests = self.guests.write();
        guests.retain(|_, entry| now.saturating_duration_since(entry.last_seen) <= grace);
        if guests.len() >= MAX_TRACKED_GUESTS && !guests.contains_key(&key) {
            return;
        }
        guests.insert(
            key,
            LiveGuestEntry {
                profile,
                last_seen: now,
            },
        );
    }

    pub fn prune_and_list_profiles(&self) -> Vec<ScaffoldingPlayerProfile> {
        let now = Instant::now();
        let grace = self.grace_period;
        let mut guests = self.guests.write();
        guests.retain(|_, entry| now.saturating_duration_since(entry.last_seen) <= grace);

        let mut list = Vec::with_capacity(guests.len() + 1);
        list.push(self.host_profile.read().clone());
        let mut guest_profiles: Vec<ScaffoldingPlayerProfile> =
            guests.values().map(|e| e.profile.clone()).collect();
        guest_profiles.sort_by(|a, b| a.name.cmp(&b.name));
        list.extend(guest_profiles);
        list
    }
}

pub struct ScaffoldingServer {
    port: u16,
    state: Arc<ScaffoldingServerState>,
    cancel: CancellationToken,
}

impl ScaffoldingServer {
    pub async fn start(state: Arc<ScaffoldingServerState>) -> AppResult<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|e| AppError::io("绑定 Scaffolding 协议端口", e))?;
        let port = listener
            .local_addr()
            .map_err(|e| AppError::io("读取 Scaffolding 监听端口", e))?
            .port();
        let cancel = CancellationToken::new();

        let state_bg = state.clone();
        let cancel_bg = cancel.clone();
        let sem = Arc::new(Semaphore::new(MAX_SCAFFOLDING_CONNS));

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = cancel_bg.cancelled() => break,
                    accepted = listener.accept() => {
                        let (stream, _) = match accepted {
                            Ok(pair) => pair,
                            Err(err) => {
                                debug!(error = %err, "Scaffolding accept error");
                                tokio::time::sleep(Duration::from_millis(50)).await;
                                continue;
                            }
                        };
                        let Ok(permit) = sem.clone().try_acquire_owned() else {
                            drop(stream);
                            continue;
                        };
                        let _ = stream.set_nodelay(true);
                        let st = state_bg.clone();
                        let conn_cancel = cancel_bg.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            handle_scaffolding_connection(stream, st, conn_cancel).await;
                        });
                    }
                }
            }
        });

        Ok(Self {
            port,
            state,
            cancel,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn state(&self) -> &Arc<ScaffoldingServerState> {
        &self.state
    }

    pub fn shutdown(&self) {
        self.cancel.cancel();
    }
}

impl Drop for ScaffoldingServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

async fn handle_scaffolding_connection<S>(
    mut stream: S,
    state: Arc<ScaffoldingServerState>,
    cancel: CancellationToken,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        let frame_res = tokio::select! {
            _ = cancel.cancelled() => break,
            timed = tokio::time::timeout(FRAME_IO_TIMEOUT, read_request_frame(&mut stream)) => {
                match timed {
                    Ok(res) => res,
                    Err(_) => {
                        debug!("Closing idle Scaffolding connection after timeout");
                        break;
                    }
                }
            }
        };
        let (kind, body) = match frame_res {
            Ok(Some(pair)) => pair,
            Ok(None) => break,
            Err(err) => {
                debug!(error = %err, "Scaffolding request rejected");
                let _ = tokio::time::timeout(
                    FRAME_IO_TIMEOUT,
                    write_response_frame(
                        &mut stream,
                        STATUS_BAD_REQUEST,
                        err.to_string().as_bytes(),
                    ),
                )
                .await;
                break;
            }
        };

        let (status, resp_body) = dispatch_scaffolding_request(&state, &kind, &body).await;
        if !matches!(
            tokio::time::timeout(
                FRAME_IO_TIMEOUT,
                write_response_frame(&mut stream, status, &resp_body),
            )
            .await,
            Ok(Ok(()))
        ) {
            break;
        }
    }
}

async fn dispatch_scaffolding_request(
    state: &ScaffoldingServerState,
    kind: &str,
    body: &[u8],
) -> (u8, Vec<u8>) {
    match kind {
        KIND_PING => {
            if body.len() >= 32 {
                return (
                    STATUS_BAD_REQUEST,
                    b"ping payload must be shorter than 32 bytes".to_vec(),
                );
            }
            (STATUS_OK, body.to_vec())
        }
        KIND_PROTOCOLS => {
            let exts = state.supported_extensions();
            let joined = exts.join("\0");
            (STATUS_OK, joined.into_bytes())
        }
        KIND_SERVER_PORT => {
            let active = state.mc_lan_active_port.load(Ordering::Acquire);
            if active == 0 {
                (STATUS_SERVER_PORT_NOT_READY, Vec::new())
            } else {
                let advertised = if state.mc_gate_port > 0 {
                    state.mc_gate_port
                } else {
                    active
                };
                (STATUS_OK, advertised.to_be_bytes().to_vec())
            }
        }
        KIND_PLAYER_PING => match serde_json::from_slice::<PlayerPingPayload>(body) {
            Ok(ping) => {
                state.upsert_guest_ping(ping);
                (STATUS_OK, Vec::new())
            }
            Err(err) => (
                STATUS_BAD_REQUEST,
                format!("invalid player_ping: {err}").into_bytes(),
            ),
        },
        KIND_PLAYER_PROFILES_LIST => {
            let list = state.prune_and_list_profiles();
            match serde_json::to_vec(&list) {
                Ok(bytes) => (STATUS_OK, bytes),
                Err(err) => (STATUS_INTERNAL_ERROR, err.to_string().into_bytes()),
            }
        }
        KIND_PLAYER_EASYTIER_ID => {
            let id = state
                .host_profile
                .read()
                .easytier_id
                .clone()
                .unwrap_or_default();
            (STATUS_OK, id.into_bytes())
        }
        PROTO_ROOM_MANIFEST_V1 => {
            if state.manifest_building.load(Ordering::Acquire)
                && state.sync_provider.read().is_none()
            {
                let notified = state.manifest_ready_notify.notified();
                let _ = tokio::time::timeout(Duration::from_secs(10), notified).await;
            }
            let provider = state.sync_provider.read().clone();
            match provider {
                Some(p) => (STATUS_OK, p.manifest_json_bytes()),
                None => (STATUS_UNSUPPORTED, b"room sync disabled".to_vec()),
            }
        }
        PROTO_BLOB_CHUNK_V1 => {
            let provider = state.sync_provider.read().clone();
            let Some(p) = provider else {
                return (STATUS_UNSUPPORTED, b"room sync disabled".to_vec());
            };
            let req: BlobChunkRequest = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => {
                    return (
                        STATUS_BAD_REQUEST,
                        format!("invalid blob chunk request: {err}").into_bytes(),
                    );
                }
            };
            if req.max_bytes == 0 || req.max_bytes > MAX_BLOB_CHUNK_BYTES {
                return (
                    STATUS_BAD_REQUEST,
                    format!("max_bytes must be within 1..={MAX_BLOB_CHUNK_BYTES}").into_bytes(),
                );
            }
            match tokio::task::spawn_blocking(move || p.read_blob_chunk(&req)).await {
                Ok(Ok(bytes)) => (STATUS_OK, bytes),
                Ok(Err((code, msg))) => (code, msg.into_bytes()),
                Err(err) => (STATUS_INTERNAL_ERROR, err.to_string().into_bytes()),
            }
        }
        _ => (
            STATUS_UNSUPPORTED,
            format!("unsupported kind: {kind}").into_bytes(),
        ),
    }
}
