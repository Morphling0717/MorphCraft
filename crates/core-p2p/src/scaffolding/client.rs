use core_types::{AppError, AppResult};
use tokio::io::{AsyncRead, AsyncWrite};

use super::{
    BlobChunkRequest, FRAME_IO_TIMEOUT, KIND_PING, KIND_PLAYER_PING, KIND_PLAYER_PROFILES_LIST,
    KIND_PROTOCOLS, KIND_SERVER_PORT, MAX_BLOB_CHUNK_BYTES, MAX_EXTENDED_FRAME_BYTES,
    MAX_STANDARD_FRAME_BYTES, PROTO_BLOB_CHUNK_V1, PROTO_ROOM_MANIFEST_V1, PlayerPingPayload,
    STATUS_OK, STATUS_SERVER_PORT_NOT_READY, ScaffoldingPlayerProfile, read_response_frame,
    write_request_frame,
};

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
