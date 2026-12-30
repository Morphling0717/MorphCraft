//! `Scaffolding-MC` Big-Endian binary framing protocol (100% cross-launcher compatible with
//! HMCL Terracotta / PCL2 CE) + homogeneous MorphCraft extensions (`morphcraft:room_manifest_v1`,
//! `morphcraft:blob_chunk_v1`).

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

use core_types::{AppError, AppResult};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tracing::debug;

pub const STATUS_OK: u8 = 0;
pub const STATUS_SERVER_PORT_NOT_READY: u8 = 32;
pub const STATUS_BAD_REQUEST: u8 = 33;
pub const STATUS_UNSUPPORTED: u8 = 34;
pub const STATUS_FORBIDDEN: u8 = 35;
pub const STATUS_NOT_FOUND: u8 = 36;
pub const STATUS_INTERNAL_ERROR: u8 = 255;

pub const KIND_PING: &str = "c:ping";
pub const KIND_PROTOCOLS: &str = "c:protocols";
pub const KIND_SERVER_PORT: &str = "c:server_port";
pub const KIND_PLAYER_PING: &str = "c:player_ping";
pub const KIND_PLAYER_PROFILES_LIST: &str = "c:player_profiles_list";
pub const KIND_PLAYER_EASYTIER_ID: &str = "c:player_easytier_id";

pub const PROTO_ROOM_MANIFEST_V1: &str = "morphcraft:room_manifest_v1";
pub const PROTO_BLOB_CHUNK_V1: &str = "morphcraft:blob_chunk_v1";

pub const MAX_STANDARD_FRAME_BYTES: u32 = 64 * 1024;
pub const MAX_EXTENDED_FRAME_BYTES: u32 = 16 * 1024 * 1024;
pub const MAX_BLOB_CHUNK_BYTES: u32 = 256 * 1024;
pub const PLAYER_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
pub const PLAYER_RECONNECT_GRACE: Duration = Duration::from_secs(15);

const MAX_SCAFFOLDING_CONNS: usize = 64;
const MAX_TRACKED_GUESTS: usize = 64;
const FRAME_IO_TIMEOUT: Duration = Duration::from_secs(20);

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    raw.trim().chars().take(max_chars).collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerPingPayload {
    pub name: String,
    pub machine_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub easytier_id: Option<String>,
    pub vendor: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ScaffoldingPlayerProfile {
    pub name: String,
    pub machine_id: String,
    pub vendor: String,
    /// `"HOST"` or `"GUEST"`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub easytier_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlobChunkRequest {
    pub relative_path: String,
    pub offset: u64,
    pub max_bytes: u32,
}

/// Callback interface implemented by `sync::host_server` to serve read-only manifest and file chunks.
pub trait HostSyncProvider: Send + Sync + 'static {
    fn manifest_json_bytes(&self) -> Vec<u8>;
    fn read_blob_chunk(&self, req: &BlobChunkRequest) -> Result<Vec<u8>, (u8, String)>;
}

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
    }

    pub fn has_sync_provider(&self) -> bool {
        self.sync_provider.read().is_some()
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
        if tokio::time::timeout(
            FRAME_IO_TIMEOUT,
            write_response_frame(&mut stream, status, &resp_body),
        )
        .await
        .is_err_and(|_| true)
        {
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
                // Expose the whitelisted gate port so EasyTier never restarts when host switches worlds!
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

pub async fn write_request_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    kind: &str,
    body: &[u8],
) -> AppResult<()> {
    let kind_bytes = kind.as_bytes();
    if kind_bytes.is_empty() || kind_bytes.len() > 255 {
        return Err(AppError::Validation(format!(
            "Scaffolding 指令名长度非法：{kind}"
        )));
    }
    let body_len = u32::try_from(body.len())
        .map_err(|_| AppError::Validation("Scaffolding 请求体超出 u32 上限".to_string()))?;

    let mut header = Vec::with_capacity(1 + kind_bytes.len() + 4);
    header.push(kind_bytes.len() as u8);
    header.extend_from_slice(kind_bytes);
    header.extend_from_slice(&body_len.to_be_bytes());

    writer
        .write_all(&header)
        .await
        .map_err(|e| AppError::io("发送 Scaffolding 请求头", e))?;
    if !body.is_empty() {
        writer
            .write_all(body)
            .await
            .map_err(|e| AppError::io("发送 Scaffolding 请求体", e))?;
    }
    writer
        .flush()
        .await
        .map_err(|e| AppError::io("刷新 Scaffolding 流", e))?;
    Ok(())
}

pub async fn read_request_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> AppResult<Option<(String, Vec<u8>)>> {
    let mut len_buf = [0u8; 1];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(AppError::io("读取 Scaffolding 指令长度", e)),
    }
    let kind_len = usize::from(len_buf[0]);
    if kind_len == 0 {
        return Err(AppError::Validation(
            "Scaffolding 指令名不能为空".to_string(),
        ));
    }
    let mut kind_buf = vec![0u8; kind_len];
    reader
        .read_exact(&mut kind_buf)
        .await
        .map_err(|e| AppError::io("读取 Scaffolding 指令名", e))?;
    let kind = String::from_utf8(kind_buf)
        .map_err(|_| AppError::Validation("Scaffolding 指令名非有效 UTF-8".to_string()))?;

    let mut body_len_buf = [0u8; 4];
    reader
        .read_exact(&mut body_len_buf)
        .await
        .map_err(|e| AppError::io("读取 Scaffolding 请求体长度", e))?;
    let body_len = u32::from_be_bytes(body_len_buf);

    let max_allowed = if kind.starts_with("morphcraft:") {
        MAX_EXTENDED_FRAME_BYTES
    } else {
        MAX_STANDARD_FRAME_BYTES
    };
    if body_len > max_allowed {
        return Err(AppError::Validation(format!(
            "Scaffolding 请求帧 '{kind}' 体积 {body_len} 超过安全上限 {max_allowed}"
        )));
    }

    let mut body = vec![0u8; body_len as usize];
    if body_len > 0 {
        reader
            .read_exact(&mut body)
            .await
            .map_err(|e| AppError::io("读取 Scaffolding 请求体", e))?;
    }
    Ok(Some((kind, body)))
}

pub async fn write_response_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    status: u8,
    body: &[u8],
) -> AppResult<()> {
    let body_len = u32::try_from(body.len())
        .map_err(|_| AppError::Internal("Scaffolding 响应体超出 u32 上限".to_string()))?;
    let mut header = [0u8; 5];
    header[0] = status;
    header[1..5].copy_from_slice(&body_len.to_be_bytes());
    writer
        .write_all(&header)
        .await
        .map_err(|e| AppError::io("发送 Scaffolding 响应头", e))?;
    if !body.is_empty() {
        writer
            .write_all(body)
            .await
            .map_err(|e| AppError::io("发送 Scaffolding 响应体", e))?;
    }
    writer
        .flush()
        .await
        .map_err(|e| AppError::io("刷新 Scaffolding 响应", e))?;
    Ok(())
}

pub async fn read_response_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
    max_body_bytes: u32,
) -> AppResult<(u8, Vec<u8>)> {
    let mut header = [0u8; 5];
    reader
        .read_exact(&mut header)
        .await
        .map_err(|e| AppError::io("读取 Scaffolding 响应头", e))?;
    let status = header[0];
    let body_len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
    if body_len > max_body_bytes {
        return Err(AppError::Validation(format!(
            "Scaffolding 响应帧体积 {body_len} 超过安全上限 {max_body_bytes}"
        )));
    }
    let mut body = vec![0u8; body_len as usize];
    if body_len > 0 {
        reader
            .read_exact(&mut body)
            .await
            .map_err(|e| AppError::io("读取 Scaffolding 响应体", e))?;
    }
    Ok((status, body))
}

/// Client helper operating over any bidirectional stream (SOCKS5 stream in production, loopback TCP in tests).
pub struct ScaffoldingClient<S> {
    stream: S,
}

impl<S: AsyncRead + AsyncWrite + Unpin> ScaffoldingClient<S> {
    pub fn new(stream: S) -> Self {
        Self { stream }
    }

    pub async fn request(
        &mut self,
        kind: &str,
        body: &[u8],
        max_resp_bytes: u32,
    ) -> AppResult<(u8, Vec<u8>)> {
        tokio::time::timeout(FRAME_IO_TIMEOUT, async {
            write_request_frame(&mut self.stream, kind, body).await?;
            read_response_frame(&mut self.stream, max_resp_bytes).await
        })
        .await
        .map_err(|_| AppError::Network {
            context: format!("Scaffolding 指令 '{kind}' 响应超时"),
            detail: "scaffolding request timeout".to_string(),
        })?
    }

    pub async fn ping(&mut self, payload: &[u8]) -> AppResult<Vec<u8>> {
        let (status, body) = self
            .request(KIND_PING, payload, MAX_STANDARD_FRAME_BYTES)
            .await?;
        if status != STATUS_OK {
            return Err(AppError::Network {
                context: "Scaffolding ping 失败".to_string(),
                detail: format!("status={status}"),
            });
        }
        Ok(body)
    }

    pub async fn negotiate_protocols(&mut self) -> AppResult<Vec<String>> {
        let (status, body) = self
            .request(KIND_PROTOCOLS, &[], MAX_STANDARD_FRAME_BYTES)
            .await?;
        if status != STATUS_OK {
            return Ok(Vec::new());
        }
        let text = String::from_utf8_lossy(&body);
        Ok(text
            .split('\0')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// Queries Host's active Minecraft port (`Ok(None)` when Host returns `status = 32` waiting for LAN).
    pub async fn get_server_port(&mut self) -> AppResult<Option<u16>> {
        let (status, body) = self
            .request(KIND_SERVER_PORT, &[], MAX_STANDARD_FRAME_BYTES)
            .await?;
        match status {
            STATUS_OK if body.len() == 2 => {
                let port = u16::from_be_bytes([body[0], body[1]]);
                Ok((port > 0).then_some(port))
            }
            STATUS_SERVER_PORT_NOT_READY => Ok(None),
            other => Err(AppError::Network {
                context: "查询房主游戏端口失败".to_string(),
                detail: format!("status={other}, len={}", body.len()),
            }),
        }
    }

    pub async fn send_player_ping(&mut self, payload: &PlayerPingPayload) -> AppResult<()> {
        let raw = serde_json::to_vec(payload)?;
        let (status, _) = self
            .request(KIND_PLAYER_PING, &raw, MAX_STANDARD_FRAME_BYTES)
            .await?;
        if status != STATUS_OK {
            return Err(AppError::Network {
                context: "房主拒绝玩家心跳".to_string(),
                detail: format!("status={status}"),
            });
        }
        Ok(())
    }

    pub async fn get_player_profiles(&mut self) -> AppResult<Vec<ScaffoldingPlayerProfile>> {
        let (status, body) = self
            .request(KIND_PLAYER_PROFILES_LIST, &[], MAX_STANDARD_FRAME_BYTES)
            .await?;
        if status != STATUS_OK {
            return Err(AppError::Network {
                context: "获取房间成员列表失败".to_string(),
                detail: format!("status={status}"),
            });
        }
        let list: Vec<ScaffoldingPlayerProfile> = serde_json::from_slice(&body)?;
        Ok(list)
    }

    pub async fn fetch_room_manifest_raw(&mut self) -> AppResult<Vec<u8>> {
        let (status, body) = self
            .request(PROTO_ROOM_MANIFEST_V1, &[], MAX_EXTENDED_FRAME_BYTES)
            .await?;
        if status != STATUS_OK {
            return Err(AppError::Network {
                context: "房主未开启环境同步或拉取清单失败".to_string(),
                detail: format!("status={status}"),
            });
        }
        Ok(body)
    }

    pub async fn fetch_blob_chunk(&mut self, req: &BlobChunkRequest) -> AppResult<Vec<u8>> {
        let raw = serde_json::to_vec(req)?;
        let (status, body) = self
            .request(PROTO_BLOB_CHUNK_V1, &raw, MAX_BLOB_CHUNK_BYTES + 1024)
            .await?;
        if status != STATUS_OK {
            let msg = String::from_utf8_lossy(&body);
            return Err(AppError::Network {
                context: format!("拉取房主文件分块 {} 失败", req.relative_path),
                detail: format!("status={status}: {msg}"),
            });
        }
        Ok(body)
    }
}
