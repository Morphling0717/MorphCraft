use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener as StdTcpListener};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use core_types::{AppError, AppResult};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

pub const MAX_CONCURRENT_MC_CONNECTIONS: usize = 64;
const SOCKS5_TIMEOUT: Duration = Duration::from_secs(6);

/// Pure-Rust RFC 1928 SOCKS5 `CONNECT` dialer (No-Auth) over a local `EasyTier` SOCKS5 portal.
pub async fn socks5_connect(
    proxy_addr: SocketAddr,
    target_host: &str,
    target_port: u16,
) -> AppResult<TcpStream> {
    tokio::time::timeout(SOCKS5_TIMEOUT, async move {
        let mut stream = TcpStream::connect(proxy_addr)
            .await
            .map_err(|e| AppError::Network {
                context: "连接本地 EasyTier SOCKS5 通道失败".to_string(),
                detail: e.to_string(),
            })?;
        let _ = stream.set_nodelay(true);

        stream
            .write_all(&[0x05, 0x01, 0x00])
            .await
            .map_err(|e| AppError::io("发送 SOCKS5 握手", e))?;
        let mut method_resp = [0u8; 2];
        stream
            .read_exact(&mut method_resp)
            .await
            .map_err(|e| AppError::io("读取 SOCKS5 握手响应", e))?;
        if method_resp[0] != 0x05 || method_resp[1] != 0x00 {
            return Err(AppError::Network {
                context: "SOCKS5 认证协商失败".to_string(),
                detail: format!("version={}, method={}", method_resp[0], method_resp[1]),
            });
        }

        let mut req = Vec::with_capacity(32);
        req.extend_from_slice(&[0x05, 0x01, 0x00]);
        if let Ok(ip) = target_host.parse::<IpAddr>() {
            match ip {
                IpAddr::V4(v4) => {
                    req.push(0x01);
                    req.extend_from_slice(&v4.octets());
                }
                IpAddr::V6(v6) => {
                    req.push(0x04);
                    req.extend_from_slice(&v6.octets());
                }
            }
        } else {
            let host_bytes = target_host.as_bytes();
            if host_bytes.is_empty() || host_bytes.len() > 255 {
                return Err(AppError::Validation(format!(
                    "无效的 SOCKS5 目标主机名：{target_host}"
                )));
            }
            req.push(0x03);
            req.push(host_bytes.len() as u8);
            req.extend_from_slice(host_bytes);
        }
        req.extend_from_slice(&target_port.to_be_bytes());

        stream
            .write_all(&req)
            .await
            .map_err(|e| AppError::io("发送 SOCKS5 CONNECT 请求", e))?;

        let mut head = [0u8; 4];
        stream
            .read_exact(&mut head)
            .await
            .map_err(|e| AppError::io("读取 SOCKS5 CONNECT 响应头", e))?;
        if head[0] != 0x05 {
            return Err(AppError::Network {
                context: "SOCKS5 响应协议版本异常".to_string(),
                detail: format!("version={}", head[0]),
            });
        }
        if head[1] != 0x00 {
            return Err(AppError::Network {
                context: format!("无法经虚拟通道连接房主 {target_host}:{target_port}"),
                detail: format!("SOCKS5 REP=0x{:02X}", head[1]),
            });
        }

        match head[3] {
            0x01 => {
                let mut skip = [0u8; 6];
                stream
                    .read_exact(&mut skip)
                    .await
                    .map_err(|e| AppError::io("读取 SOCKS5 IPv4 绑定地址", e))?;
            }
            0x04 => {
                let mut skip = [0u8; 18];
                stream
                    .read_exact(&mut skip)
                    .await
                    .map_err(|e| AppError::io("读取 SOCKS5 IPv6 绑定地址", e))?;
            }
            0x03 => {
                let mut len_buf = [0u8; 1];
                stream
                    .read_exact(&mut len_buf)
                    .await
                    .map_err(|e| AppError::io("读取 SOCKS5 域名长度", e))?;
                let mut skip = vec![0u8; usize::from(len_buf[0]) + 2];
                stream
                    .read_exact(&mut skip)
                    .await
                    .map_err(|e| AppError::io("读取 SOCKS5 域名绑定地址", e))?;
            }
            other => {
                return Err(AppError::Network {
                    context: "SOCKS5 绑定地址类型异常".to_string(),
                    detail: format!("atyp=0x{other:02X}"),
                });
            }
        }

        Ok(stream)
    })
    .await
    .map_err(|_| AppError::Network {
        context: format!("经虚拟通道连接房主 {target_host}:{target_port} 超时"),
        detail: "SOCKS5 connect timeout".to_string(),
    })?
}

/// Host-side dynamic local TCP gate (`127.0.0.1:<gate_port>` -> `127.0.0.1:<actual_mc_port>`).
/// Bound BEFORE launching `easytier-core` and pinned into `tcp_whitelist = [scaffolding, gate]`.
pub struct HostMcGate {
    gate_port: u16,
    target_mc_port: Arc<AtomicU16>,
    cancel: CancellationToken,
}

impl HostMcGate {
    pub async fn start() -> AppResult<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|e| AppError::io("绑定房主本地游戏转发端口", e))?;
        let gate_port = listener
            .local_addr()
            .map_err(|e| AppError::io("读取本地转发端口", e))?
            .port();
        let target_mc_port = Arc::new(AtomicU16::new(0));
        let cancel = CancellationToken::new();

        let target_clone = target_mc_port.clone();
        let cancel_clone = cancel.clone();
        let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_MC_CONNECTIONS));

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = cancel_clone.cancelled() => break,
                    accepted = listener.accept() => {
                        let (mut inbound, peer_addr) = match accepted {
                            Ok(pair) => pair,
                            Err(err) => {
                                debug!(error = %err, "HostMcGate accept error");
                                tokio::time::sleep(Duration::from_millis(50)).await;
                                continue;
                            }
                        };
                        let target = target_clone.load(Ordering::Acquire);
                        if target == 0 {
                            drop(inbound);
                            continue;
                        }
                        let Ok(permit) = sem.clone().try_acquire_owned() else {
                            warn!(peer = %peer_addr, "HostMcGate reached max concurrent connections");
                            drop(inbound);
                            continue;
                        };
                        let _ = inbound.set_nodelay(true);
                        let conn_cancel = cancel_clone.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            let mut outbound = match connect_local_mc(target).await {
                                Ok(s) => s,
                                Err(err) => {
                                    debug!(target_port = target, error = %err, "HostMcGate upstream connect failed");
                                    return;
                                }
                            };
                            let _ = outbound.set_nodelay(true);
                            tokio::select! {
                                _ = conn_cancel.cancelled() => {}
                                _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound) => {}
                            }
                        });
                    }
                }
            }
        });

        Ok(Self {
            gate_port,
            target_mc_port,
            cancel,
        })
    }

    pub fn gate_port(&self) -> u16 {
        self.gate_port
    }

    pub fn target_mc_port(&self) -> Option<u16> {
        let p = self.target_mc_port.load(Ordering::Acquire);
        (p > 0).then_some(p)
    }

    pub fn set_target_mc_port(&self, port: Option<u16>) {
        self.target_mc_port
            .store(port.unwrap_or(0), Ordering::Release);
    }

    pub fn shutdown(&self) {
        self.target_mc_port.store(0, Ordering::Release);
        self.cancel.cancel();
    }
}

impl Drop for HostMcGate {
    fn drop(&mut self) {
        self.shutdown();
    }
}

async fn connect_local_mc(port: u16) -> std::io::Result<TcpStream> {
    match TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await {
        Ok(s) => Ok(s),
        Err(v4_err) => TcpStream::connect((Ipv6Addr::LOCALHOST, port))
            .await
            .map_err(|_| v4_err),
    }
}

/// Reserves a free local TCP port on `127.0.0.1` for EasyTier RPC or SOCKS5 portals.
pub fn allocate_ephemeral_local_port() -> AppResult<u16> {
    let listener = StdTcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|e| AppError::io("分配本地临时端口", e))?;
    let port = listener
        .local_addr()
        .map_err(|e| AppError::io("读取分配的临时端口", e))?
        .port();
    drop(listener);
    Ok(port)
}
