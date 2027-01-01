//! Multi-NIC Minecraft LAN multicast detector (`224.0.2.60:4445` & `[FF75:230::60]:4445`),
//! self-loopback proxy-port filter, Guest local TCP proxy (`127.0.0.1`), and 1.5s LAN beacon injector.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_types::{AppError, AppResult};
use dashmap::DashSet;
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type as SocketType};
use specta::Type;
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::tunnel::{MAX_CONCURRENT_MC_CONNECTIONS, socks5_connect};

pub const MC_LAN_MULTICAST_V4: Ipv4Addr = Ipv4Addr::new(224, 0, 2, 60);
pub const MC_LAN_MULTICAST_V6: Ipv6Addr = Ipv6Addr::new(0xff75, 0x0230, 0, 0, 0, 0, 0, 0x0060);
pub const MC_LAN_PORT: u16 = 4445;

const LAN_WORLD_TTL: Duration = Duration::from_secs(10);
const LAN_INJECT_INTERVAL: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DetectedLanWorld {
    pub motd: String,
    pub port: u16,
}

/// Parses Minecraft's `[MOTD]...[/MOTD][AD]<port>[/AD]` LAN multicast beacon.
///
/// Supports empty MOTD, multiline MOTD, CJK UTF-8, and stray trailing whitespace/null bytes.
pub fn parse_lan_beacon(payload: &str) -> Option<DetectedLanWorld> {
    let ad_start = payload.find("[AD]")? + "[AD]".len();
    let ad_end_rel = payload[ad_start..].find("[/AD]")?;
    let port_str = payload[ad_start..ad_start + ad_end_rel].trim();
    let port: u16 = port_str.parse().ok()?;
    if port == 0 {
        return None;
    }

    let motd = if let Some(m_start_idx) = payload.find("[MOTD]") {
        let start = m_start_idx + "[MOTD]".len();
        if let Some(end_rel) = payload[start..].find("[/MOTD]") {
            payload[start..start + end_rel].to_string()
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    Some(DetectedLanWorld { motd, port })
}

fn sanitize_lan_beacon_motd(raw: &str) -> String {
    let mut clean: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '\r' | '\n' | '\0') || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    for tag in ["[/MOTD]", "[MOTD]", "[/AD]", "[AD]"] {
        while let Some(pos) = clean.to_ascii_uppercase().find(tag) {
            clean.replace_range(pos..pos + tag.len(), "");
        }
    }
    clean
}

/// Formats a standard Minecraft LAN multicast packet for Guest discovery while stripping
/// any spoofed `[/MOTD]` or `[AD]`/`[/AD]` control tags inside `motd`.
pub fn format_lan_beacon(motd: &str, local_port: u16) -> String {
    let clean_motd = sanitize_lan_beacon_motd(motd);
    format!("[MOTD]{clean_motd}[/MOTD][AD]{local_port}[/AD]")
}

/// Discovers active local IPv4 addresses across NICs so multicast joins succeed even when
/// Clash TUN / WSL2 / Hyper-V / VMware virtual adapters hijack the OS default route.
pub fn discover_local_ipv4_interfaces() -> Vec<Ipv4Addr> {
    let mut set = HashSet::new();
    set.insert(Ipv4Addr::UNSPECIFIED);
    set.insert(Ipv4Addr::LOCALHOST);

    let probe_targets = [
        "192.168.0.1:80",
        "192.168.1.1:80",
        "10.0.0.1:80",
        "172.16.0.1:80",
        "223.5.5.5:53",
        "114.114.114.114:53",
        "1.1.1.1:53",
    ];
    for target in probe_targets {
        if let Ok(sock) = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
            && sock.connect(target).is_ok()
            && let Ok(SocketAddr::V4(local)) = sock.local_addr()
        {
            let ip = *local.ip();
            if !ip.is_unspecified() {
                set.insert(ip);
            }
        }
    }

    let mut out: Vec<Ipv4Addr> = set.into_iter().collect();
    out.sort();
    out
}

/// Discovers active local IPv6 addresses across NICs (`::1` + outbound interface IPs).
pub fn discover_local_ipv6_interfaces() -> HashSet<Ipv6Addr> {
    let mut set = HashSet::new();
    set.insert(Ipv6Addr::LOCALHOST);
    for target in ["[2400:3200::1]:53", "[2606:4700:4700::1111]:53"] {
        if let Ok(sock) = std::net::UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0))
            && sock.connect(target).is_ok()
            && let Ok(SocketAddr::V6(local)) = sock.local_addr()
        {
            let ip = *local.ip();
            if !ip.is_unspecified() {
                set.insert(ip);
            }
        }
    }
    set
}

fn is_local_host_source_ip(
    src_ip: IpAddr,
    local_v4s: &HashSet<Ipv4Addr>,
    local_v6s: &HashSet<Ipv6Addr>,
) -> bool {
    match src_ip {
        IpAddr::V4(v4) => v4.is_loopback() || local_v4s.contains(&v4),
        IpAddr::V6(v6) => {
            if let Some(mapped_v4) = v6.to_ipv4_mapped() {
                mapped_v4.is_loopback() || local_v4s.contains(&mapped_v4)
            } else {
                v6.is_loopback() || local_v6s.contains(&v6)
            }
        }
    }
}

fn bind_multicast_receiver_v4() -> std::io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, SocketType::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(all(unix, not(target_os = "solaris"), not(target_os = "illumos")))]
    {
        let _ = socket.set_reuse_port(true);
    }
    let addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, MC_LAN_PORT);
    socket.bind(&addr.into())?;

    let mut joined_any = false;
    for iface in discover_local_ipv4_interfaces() {
        if socket
            .join_multicast_v4(&MC_LAN_MULTICAST_V4, &iface)
            .is_ok()
        {
            joined_any = true;
        }
    }
    if !joined_any {
        let _ = socket.join_multicast_v4(&MC_LAN_MULTICAST_V4, &Ipv4Addr::UNSPECIFIED);
    }
    socket.set_nonblocking(true)?;
    let std_sock: std::net::UdpSocket = socket.into();
    UdpSocket::from_std(std_sock)
}

fn bind_multicast_receiver_v6() -> std::io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV6, SocketType::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    let _ = socket.set_only_v6(true);
    #[cfg(all(unix, not(target_os = "solaris"), not(target_os = "illumos")))]
    {
        let _ = socket.set_reuse_port(true);
    }
    let addr = SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, MC_LAN_PORT, 0, 0);
    socket.bind(&addr.into())?;
    let _ = socket.join_multicast_v6(&MC_LAN_MULTICAST_V6, 0);
    socket.set_nonblocking(true)?;
    let std_sock: std::net::UdpSocket = socket.into();
    UdpSocket::from_std(std_sock)
}

/// Evaluates an incoming LAN beacon against `active_proxy_ports` to prevent self-loopback detection.
pub fn filter_detected_lan_beacon(
    payload: &str,
    active_proxy_ports: &DashSet<u16>,
) -> Option<DetectedLanWorld> {
    let world = parse_lan_beacon(payload)?;
    if active_proxy_ports.contains(&world.port) {
        return None;
    }
    Some(world)
}

/// Spawns a multi-NIC IPv4+IPv6 Minecraft LAN detector feeding a `watch` channel.
pub fn spawn_lan_detector(
    active_proxy_ports: Arc<DashSet<u16>>,
    cancel: CancellationToken,
) -> watch::Receiver<Option<DetectedLanWorld>> {
    let (tx, rx) = watch::channel(None);

    tokio::spawn(async move {
        let sock_v4 = match bind_multicast_receiver_v4() {
            Ok(s) => Some(s),
            Err(err) => {
                warn!(error = %err, "Failed to bind IPv4 UDP 4445 LAN detector; manual port input remains available");
                None
            }
        };
        let sock_v6 = bind_multicast_receiver_v6().ok();

        if sock_v4.is_none() && sock_v6.is_none() {
            return;
        }

        let mut local_v4s: HashSet<Ipv4Addr> =
            discover_local_ipv4_interfaces().into_iter().collect();
        let mut local_v6s: HashSet<Ipv6Addr> = discover_local_ipv6_interfaces();
        let mut last_nic_refresh = Instant::now();

        let mut seen_worlds: HashMap<u16, (DetectedLanWorld, Instant)> = HashMap::new();
        let mut buf_v4 = [0u8; 2048];
        let mut buf_v6 = [0u8; 2048];
        let mut prune_tick = tokio::time::interval(Duration::from_secs(2));
        prune_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let update_watch =
            |seen: &HashMap<u16, (DetectedLanWorld, Instant)>,
             tx: &watch::Sender<Option<DetectedLanWorld>>| {
                let newest = seen
                    .values()
                    .max_by_key(|(_, ts)| *ts)
                    .map(|(w, _)| w.clone());
                if *tx.borrow() != newest {
                    let _ = tx.send(newest);
                }
            };

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = prune_tick.tick() => {
                    let now = Instant::now();
                    if now.saturating_duration_since(last_nic_refresh) >= Duration::from_secs(10) {
                        local_v4s = discover_local_ipv4_interfaces().into_iter().collect();
                        local_v6s = discover_local_ipv6_interfaces();
                        last_nic_refresh = now;
                    }
                    seen_worlds.retain(|_, (_, ts)| now.saturating_duration_since(*ts) <= LAN_WORLD_TTL);
                    update_watch(&seen_worlds, &tx);
                }
                res = async {
                    match &sock_v4 {
                        Some(s) => s.recv_from(&mut buf_v4).await,
                        None => std::future::pending().await,
                    }
                } => {
                    if let Ok((len, src)) = res
                        && is_local_host_source_ip(src.ip(), &local_v4s, &local_v6s)
                    {
                        let text = String::from_utf8_lossy(&buf_v4[..len]);
                        if let Some(world) = filter_detected_lan_beacon(&text, &active_proxy_ports) {
                            seen_worlds.insert(world.port, (world, Instant::now()));
                            update_watch(&seen_worlds, &tx);
                        }
                    }
                }
                res = async {
                    match &sock_v6 {
                        Some(s) => s.recv_from(&mut buf_v6).await,
                        None => std::future::pending().await,
                    }
                } => {
                    if let Ok((len, src)) = res
                        && is_local_host_source_ip(src.ip(), &local_v4s, &local_v6s)
                    {
                        let text = String::from_utf8_lossy(&buf_v6[..len]);
                        if let Some(world) = filter_detected_lan_beacon(&text, &active_proxy_ports) {
                            seen_worlds.insert(world.port, (world, Instant::now()));
                            update_watch(&seen_worlds, &tx);
                        }
                    }
                }
            }
        }
    });

    rx
}

/// Guest-side loopback TCP proxy (`127.0.0.1:<local_port>` -> EasyTier SOCKS5 -> Host MC gate)
/// plus 1.5s local LAN multicast beacon injector so Guest Minecraft sees the room automatically.
pub struct GuestLanProxy {
    local_port: u16,
    active_proxy_ports: Arc<DashSet<u16>>,
    cancel: CancellationToken,
}

impl GuestLanProxy {
    pub async fn start(
        preferred_port: u16,
        socks5_addr: SocketAddr,
        host_vip: String,
        host_mc_port: u16,
        beacon_motd: String,
        active_proxy_ports: Arc<DashSet<u16>>,
    ) -> AppResult<Self> {
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, preferred_port)).await {
            Ok(l) => l,
            Err(_) => TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                .await
                .map_err(|e| AppError::io("绑定本地联机映射端口", e))?,
        };
        let local_port = listener
            .local_addr()
            .map_err(|e| AppError::io("读取本地联机端口", e))?
            .port();

        active_proxy_ports.insert(local_port);
        let cancel = CancellationToken::new();

        // 1. Bidirectional TCP <-> SOCKS5 bridge
        let tcp_cancel = cancel.clone();
        let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_MC_CONNECTIONS));
        let host_vip_tcp = host_vip.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tcp_cancel.cancelled() => break,
                    accepted = listener.accept() => {
                        let (mut local_stream, peer) = match accepted {
                            Ok(pair) => pair,
                            Err(err) => {
                                debug!(error = %err, "GuestLanProxy accept error");
                                tokio::time::sleep(Duration::from_millis(50)).await;
                                continue;
                            }
                        };
                        let Ok(permit) = sem.clone().try_acquire_owned() else {
                            warn!(peer = %peer, "GuestLanProxy reached max concurrent connections");
                            drop(local_stream);
                            continue;
                        };
                        let _ = local_stream.set_nodelay(true);
                        let host_vip_conn = host_vip_tcp.clone();
                        let conn_cancel = tcp_cancel.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            let mut remote_stream = match socks5_connect(socks5_addr, &host_vip_conn, host_mc_port).await {
                                Ok(s) => s,
                                Err(err) => {
                                    debug!(error = %err, "GuestLanProxy SOCKS5 dial failed");
                                    return;
                                }
                            };
                            tokio::select! {
                                _ = conn_cancel.cancelled() => {}
                                _ = tokio::io::copy_bidirectional(&mut local_stream, &mut remote_stream) => {}
                            }
                        });
                    }
                }
            }
        });

        // 2. 1.5s local-only LAN multicast beacon injector (`TTL=0` + `loop=true` so synthetic
        //    Guest beacons NEVER leak out onto the physical LAN switch or cross-trigger other PCs!)
        let beacon_cancel = cancel.clone();
        let beacon_packet = format_lan_beacon(&beacon_motd, local_port).into_bytes();
        tokio::spawn(async move {
            let mut senders_v4 = Vec::new();
            for iface in discover_local_ipv4_interfaces() {
                if let Ok(sock) = UdpSocket::bind((iface, 0)).await {
                    let _ = sock.set_multicast_ttl_v4(0);
                    let _ = sock.set_multicast_loop_v4(true);
                    senders_v4.push(sock);
                }
            }
            let sender_v6 = Socket::new(Domain::IPV6, SocketType::DGRAM, Some(Protocol::UDP))
                .ok()
                .and_then(|s| {
                    let _ = s.set_only_v6(true);
                    let _ = s.set_multicast_hops_v6(0);
                    let _ = s.set_multicast_loop_v6(true);
                    let bind_addr = SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, 0, 0, 0);
                    s.bind(&bind_addr.into()).ok()?;
                    s.set_nonblocking(true).ok()?;
                    let std_sock: std::net::UdpSocket = s.into();
                    UdpSocket::from_std(std_sock).ok()
                });
            let dst_v4 = SocketAddr::new(IpAddr::V4(MC_LAN_MULTICAST_V4), MC_LAN_PORT);
            let dst_v6 = SocketAddr::new(IpAddr::V6(MC_LAN_MULTICAST_V6), MC_LAN_PORT);

            let mut tick = tokio::time::interval(LAN_INJECT_INTERVAL);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = beacon_cancel.cancelled() => break,
                    _ = tick.tick() => {
                        for sock in &senders_v4 {
                            let _ = sock.send_to(&beacon_packet, dst_v4).await;
                        }
                        if let Some(ref s6) = sender_v6 {
                            let _ = s6.send_to(&beacon_packet, dst_v6).await;
                        }
                    }
                }
            }
        });

        info!(local_port, host_vip = %host_vip, host_mc_port, "Started Guest LAN proxy & beacon");
        Ok(Self {
            local_port,
            active_proxy_ports,
            cancel,
        })
    }

    pub fn local_port(&self) -> u16 {
        self.local_port
    }

    pub fn shutdown(&self) {
        self.cancel.cancel();
        self.active_proxy_ports.remove(&self.local_port);
    }
}

impl Drop for GuestLanProxy {
    fn drop(&mut self) {
        self.shutdown();
    }
}
