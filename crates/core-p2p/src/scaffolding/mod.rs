//! `Scaffolding-MC` Big-Endian binary framing protocol (100% cross-launcher compatible with
//! HMCL Terracotta / PCL2 CE) + homogeneous MorphCraft extensions (`morphcraft:room_manifest_v1`,
//! `morphcraft:blob_chunk_v1`).

mod client;
mod server;

use std::time::Duration;

use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub use self::client::ScaffoldingClient;
pub use self::server::{ScaffoldingServer, ScaffoldingServerState};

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
