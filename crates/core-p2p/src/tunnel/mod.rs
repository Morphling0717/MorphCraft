//! Zero-admin `EasyTier (no-tun + smoltcp)` daemon lifecycle, least-privilege port firewall,
//! dynamic `HostMcGate` TCP forwarder, pure-Rust RFC 1928 SOCKS5 client, and `easytier-cli` peer poller.

mod peers;
mod socks_and_gate;

pub use peers::{
    DiscoveredHostEndpoint, EasyTierPeerInfo, PeerConnectionKind, find_scaffolding_host_peer,
    parse_easytier_peers_output, query_easytier_peers,
};
pub use socks_and_gate::{
    HostMcGate, MAX_CONCURRENT_MC_CONNECTIONS, allocate_ephemeral_local_port, socks5_connect,
};

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use core_types::{AppError, AppResult, ResolvedAppPaths};
use serde::Serialize;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tracing::{debug, info};
use uuid::Uuid;

use crate::room_code::ParsedRoomCode;
use crate::runtime::{
    ResolvedEasyTierBinaries, clear_active_daemon_record_if_pid, record_active_daemon_pid,
};

pub const HOST_VIRTUAL_IPV4: &str = "10.144.144.1";
pub const HOST_HOSTNAME_PREFIX: &str = "scaffolding-mc-server-";

#[cfg(windows)]
pub(super) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone)]
pub enum EasyTierRoleConfig {
    Host {
        scaffolding_port: u16,
        mc_gate_port: u16,
    },
    Guest {
        socks5_port: u16,
    },
}

#[derive(Debug, Serialize)]
struct EasyTierTomlFile {
    instance_name: String,
    hostname: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    ipv4: Option<String>,
    dhcp: bool,
    listeners: Vec<String>,
    rpc_portal: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    socks5_proxy: Option<String>,
    tcp_whitelist: Vec<String>,
    udp_whitelist: Vec<String>,
    network_identity: EasyTierNetworkIdentityToml,
    #[serde(rename = "peer")]
    peers: Vec<EasyTierPeerToml>,
    flags: EasyTierFlagsToml,
}

#[derive(Debug, Serialize)]
struct EasyTierNetworkIdentityToml {
    network_name: String,
    network_secret: String,
}

#[derive(Debug, Serialize)]
struct EasyTierPeerToml {
    uri: String,
}

#[derive(Debug, Serialize)]
struct EasyTierFlagsToml {
    no_tun: bool,
    use_smoltcp: bool,
    enable_ipv6: bool,
    enable_encryption: bool,
    latency_first: bool,
    multi_thread: bool,
}

/// Renders a strictly typed, injection-free `easytier.toml` configuration.
pub fn build_easytier_toml(
    room_code: &ParsedRoomCode,
    role: &EasyTierRoleConfig,
    rpc_port: u16,
    peer_urls: &[String],
) -> AppResult<String> {
    let instance_name = format!("mc-{}", &Uuid::now_v7().simple().to_string()[..8]);
    let (hostname, ipv4, dhcp, socks5_proxy, tcp_whitelist) = match *role {
        EasyTierRoleConfig::Host {
            scaffolding_port,
            mc_gate_port,
        } => (
            format!("{HOST_HOSTNAME_PREFIX}{scaffolding_port}"),
            Some(HOST_VIRTUAL_IPV4.to_string()),
            false,
            None,
            vec![scaffolding_port.to_string(), mc_gate_port.to_string()],
        ),
        EasyTierRoleConfig::Guest { socks5_port } => (
            format!(
                "morphcraft-guest-{}",
                &Uuid::now_v7().simple().to_string()[..8]
            ),
            None,
            true,
            Some(format!("socks5://127.0.0.1:{socks5_port}")),
            Vec::new(),
        ),
    };

    let cfg = EasyTierTomlFile {
        instance_name,
        hostname,
        ipv4,
        dhcp,
        listeners: vec![
            "tcp://0.0.0.0:0".to_string(),
            "udp://0.0.0.0:0".to_string(),
            "tcp://[::]:0".to_string(),
            "udp://[::]:0".to_string(),
        ],
        rpc_portal: format!("127.0.0.1:{rpc_port}"),
        socks5_proxy,
        tcp_whitelist,
        udp_whitelist: Vec::new(),
        network_identity: EasyTierNetworkIdentityToml {
            network_name: room_code.network_name.clone(),
            network_secret: room_code.network_secret.clone(),
        },
        peers: peer_urls
            .iter()
            .map(|u| EasyTierPeerToml { uri: u.clone() })
            .collect(),
        flags: EasyTierFlagsToml {
            no_tun: true,
            use_smoltcp: true,
            enable_ipv6: true,
            enable_encryption: true,
            latency_first: true,
            multi_thread: true,
        },
    };

    toml::to_string_pretty(&cfg)
        .map_err(|e| AppError::Internal(format!("生成 EasyTier TOML 配置失败: {e}")))
}

pub struct EasyTierDaemon {
    child: Child,
    pid: Option<u32>,
    rpc_port: u16,
    socks5_port: Option<u16>,
    cli_path: Option<PathBuf>,
    config_dir: PathBuf,
    paths: ResolvedAppPaths,
}

impl EasyTierDaemon {
    pub async fn spawn(
        paths: &ResolvedAppPaths,
        binaries: &ResolvedEasyTierBinaries,
        room_code: &ParsedRoomCode,
        role: EasyTierRoleConfig,
        peer_urls: &[String],
    ) -> AppResult<Self> {
        let mut last_err = None;
        for attempt in 0..3u8 {
            let candidate_role = match role {
                EasyTierRoleConfig::Guest { socks5_port } if attempt > 0 => {
                    EasyTierRoleConfig::Guest {
                        socks5_port: allocate_ephemeral_local_port().unwrap_or(socks5_port),
                    }
                }
                ref other => other.clone(),
            };
            match Self::spawn_once(paths, binaries, room_code, candidate_role, peer_urls).await {
                Ok(daemon) => return Ok(daemon),
                Err(err) => {
                    last_err = Some(err);
                }
            }
        }
        Err(last_err
            .unwrap_or_else(|| AppError::Internal("启动 EasyTier 联机内核失败".to_string())))
    }

    async fn spawn_once(
        paths: &ResolvedAppPaths,
        binaries: &ResolvedEasyTierBinaries,
        room_code: &ParsedRoomCode,
        role: EasyTierRoleConfig,
        peer_urls: &[String],
    ) -> AppResult<Self> {
        let rpc_port = allocate_ephemeral_local_port()?;
        let socks5_port = match role {
            EasyTierRoleConfig::Guest { socks5_port } => Some(socks5_port),
            EasyTierRoleConfig::Host { .. } => None,
        };

        let toml_text = build_easytier_toml(room_code, &role, rpc_port, peer_urls)?;
        let config_dir = paths
            .store_dir
            .join("caches")
            .join("p2p")
            .join(format!("session-{}", Uuid::now_v7().simple()));
        let config_dir_for_write = config_dir.clone();
        let config_path = tokio::task::spawn_blocking(move || -> AppResult<PathBuf> {
            fs::create_dir_all(&config_dir_for_write)
                .map_err(|e| AppError::io("创建联机配置临时目录", e))?;
            let cfg_p = config_dir_for_write.join("easytier.toml");
            write_private_config_file(&cfg_p, toml_text.as_bytes())?;
            Ok(cfg_p)
        })
        .await
        .map_err(|e| AppError::Internal(format!("写入联机配置线程异常: {e}")))??;

        let mut cmd = Command::new(&binaries.core_path);
        cmd.arg("--config-file")
            .arg(&config_path)
            .arg("--rpc-portal")
            .arg(format!("127.0.0.1:{rpc_port}"))
            .arg("--console-log-level")
            .arg("warn")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| {
            let _ = fs::remove_dir_all(&config_dir);
            AppError::io("启动 EasyTier 联机内核", e)
        })?;

        let pid = child.id();
        if let Some(p) = pid {
            let paths_for_rec = paths.clone();
            tokio::spawn(async move {
                let _ = tokio::task::spawn_blocking(move || {
                    record_active_daemon_pid(&paths_for_rec, p);
                })
                .await;
            });
            info!(
                pid = p,
                rpc_port, "Spawned EasyTier (no-tun) sidecar daemon"
            );
        }

        let stderr_tail = Arc::new(parking_lot::Mutex::new(String::new()));
        if let Some(stdout) = child.stdout.take() {
            let tail_out = stderr_tail.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    debug!(target: "easytier_core::stdout", "{line}");
                    let mut buf = tail_out.lock();
                    if buf.len() < 2048 {
                        buf.push_str(&line);
                        buf.push('\n');
                    }
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let tail_err = stderr_tail.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    debug!(target: "easytier_core::stderr", "{line}");
                    let mut buf = tail_err.lock();
                    if buf.len() < 2048 {
                        buf.push_str(&line);
                        buf.push('\n');
                    }
                }
            });
        }

        tokio::time::sleep(Duration::from_millis(25)).await;
        if let Ok(Some(exit_status)) = child.try_wait() {
            let paths_clean = paths.clone();
            let cfg_clean = config_dir.clone();
            let _ = tokio::task::spawn_blocking(move || {
                clear_active_daemon_record_if_pid(&paths_clean, pid);
                let _ = fs::remove_dir_all(&cfg_clean);
            })
            .await;
            let detail = stderr_tail.lock().trim().to_string();
            return Err(AppError::Internal(format!(
                "EasyTier 联机内核启动后异常退出（{exit_status}）{}",
                if detail.is_empty() {
                    String::new()
                } else {
                    format!("：{detail}")
                }
            )));
        }

        Ok(Self {
            child,
            pid,
            rpc_port,
            socks5_port,
            cli_path: binaries.cli_path.clone(),
            config_dir,
            paths: paths.clone(),
        })
    }

    pub fn rpc_port(&self) -> u16 {
        self.rpc_port
    }

    pub fn socks5_addr(&self) -> Option<SocketAddr> {
        self.socks5_port
            .map(|p| SocketAddr::from((Ipv4Addr::LOCALHOST, p)))
    }

    pub fn cli_path(&self) -> Option<&Path> {
        self.cli_path.as_deref()
    }

    /// Checks whether `easytier-core` exited unexpectedly while the room is active.
    pub fn try_exit_status(&mut self) -> Option<std::process::ExitStatus> {
        self.child.try_wait().ok().flatten()
    }

    pub async fn shutdown(mut self) {
        let _ = self.child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
        clear_active_daemon_record_if_pid(&self.paths, self.pid);
        let _ = fs::remove_dir_all(&self.config_dir);
    }

    pub fn shutdown_blocking_cleanup(&mut self) {
        let _ = self.child.start_kill();
        clear_active_daemon_record_if_pid(&self.paths, self.pid);
        let _ = fs::remove_dir_all(&self.config_dir);
    }
}

impl Drop for EasyTierDaemon {
    fn drop(&mut self) {
        self.shutdown_blocking_cleanup();
    }
}

fn write_private_config_file(path: &Path, data: &[u8]) -> AppResult<()> {
    fs::write(path, data).map_err(|e| AppError::io("写入 EasyTier 配置文件", e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}
