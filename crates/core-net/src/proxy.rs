use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use core_types::{AppError, AppResult, NetworkProxyConfig, ProxyMode};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, Proxy, redirect::Policy};
use tracing::warn;

use crate::mirror::{is_dns_resolved_ip_safe, is_lan_permitted_dns_ip_safe, is_safe_redirect_hop};

/// Compliant launcher User-Agent — never spoof browsers or other launchers.
pub const MORPHCRAFT_USER_AGENT: &str = concat!(
    "MorphCraft/",
    env!("CARGO_PKG_VERSION"),
    " (Contact: https://github.com/Morphling0717/MorphCraft)"
);

static CRYPTO_PROVIDER_INIT: OnceLock<()> = OnceLock::new();

/// Ensures `rustls` uses the `ring` crypto provider across the entire process
/// (shared with `tauri-plugin-updater` without requiring `aws-lc-rs` CMake/NASM on Windows).
#[allow(deprecated)]
pub fn ensure_rustls_ring_provider() {
    CRYPTO_PROVIDER_INIT.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Strict public-Internet DNS resolver defending against DNS rebinding into loopback / RFC1918 LAN /
/// link-local / CGNAT / ULA / cloud IMDS endpoints while preserving `localhost` / IP literals (for
/// local tests) and Clash/Mihomo Fake-IP (`198.18.0.0/15`).
struct SafeDnsResolver {
    allow_private_lan: bool,
}

impl Resolve for SafeDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        let allow_lan = self.allow_private_lan;
        Box::pin(async move {
            let host_lower = host.trim_end_matches('.').to_ascii_lowercase();
            let is_local_literal = host_lower == "localhost"
                || host_lower.ends_with(".localhost")
                || host_lower.parse::<std::net::IpAddr>().is_ok();

            let raw_addrs = tokio::net::lookup_host((host.as_str(), 0)).await?;
            let filtered: Vec<SocketAddr> = raw_addrs
                .filter(|sa| {
                    if is_local_literal {
                        true
                    } else if allow_lan {
                        is_lan_permitted_dns_ip_safe(sa.ip())
                    } else {
                        is_dns_resolved_ip_safe(sa.ip())
                    }
                })
                .collect();

            if filtered.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("安全策略已拦截指向受限地址的域名解析: {host}"),
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            let iter: Addrs = Box::new(filtered.into_iter());
            Ok(iter)
        })
    }
}

/// Redirect policy enforcing hop limits + SSRF/downgrade protection on BOTH the initial origin
/// and the immediate previous hop (blocking multi-hop boomerang redirects).
fn build_safe_redirect_policy() -> Policy {
    Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error(std::io::Error::other("重定向次数超过安全上限 (10 次)"));
        }
        let target = attempt.url();
        let first_ok = attempt
            .previous()
            .first()
            .is_none_or(|initial| is_safe_redirect_hop(initial, target));
        let prev_ok = attempt
            .previous()
            .last()
            .is_none_or(|prev| is_safe_redirect_hop(prev, target));
        if !first_ok || !prev_ok {
            let blocked_url = target.to_string();
            return attempt.error(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("安全策略已拦截不安全的重定向目标: {blocked_url}"),
            ));
        }
        attempt.follow()
    })
}

#[derive(Clone)]
pub struct HttpClientPair {
    pub primary: Client,
    pub direct_bypass: Client,
    pub fresh_primary: Client,
    pub fresh_direct: Client,
    pub no_redirect_primary: Client,
    pub no_redirect_direct: Client,
    /// Dedicated no-redirect clients permitting private RFC1918/ULA DNS resolution strictly for
    /// user-configured self-hosted campus/NAS Yggdrasil skin servers (still blocking loopback/IMDS).
    pub lan_no_redirect_primary: Client,
    pub lan_no_redirect_direct: Client,
    pub proxy_mode: ProxyMode,
}

impl HttpClientPair {
    pub fn build(proxy_cfg: &NetworkProxyConfig) -> AppResult<Self> {
        ensure_rustls_ring_provider();

        let direct_bypass = build_client(
            ProxyMode::Direct,
            None,
            build_safe_redirect_policy(),
            16,
            false,
        )?;
        let fresh_direct = build_client(
            ProxyMode::Direct,
            None,
            build_safe_redirect_policy(),
            0,
            false,
        )?;
        let no_redirect_direct = build_client(ProxyMode::Direct, None, Policy::none(), 16, false)?;
        let lan_no_redirect_direct =
            build_client(ProxyMode::Direct, None, Policy::none(), 8, true)?;

        let primary = match build_client(
            proxy_cfg.mode,
            proxy_cfg.url.as_deref(),
            build_safe_redirect_policy(),
            16,
            false,
        ) {
            Ok(c) => c,
            Err(err) if proxy_cfg.mode == ProxyMode::Custom => return Err(err),
            Err(err) => {
                warn!(error = %err, "Proxy client build failed; falling back to direct client");
                direct_bypass.clone()
            }
        };
        let fresh_primary = match build_client(
            proxy_cfg.mode,
            proxy_cfg.url.as_deref(),
            build_safe_redirect_policy(),
            0,
            false,
        ) {
            Ok(c) => c,
            Err(err) if proxy_cfg.mode == ProxyMode::Custom => return Err(err),
            Err(_) => fresh_direct.clone(),
        };
        let no_redirect_primary = match build_client(
            proxy_cfg.mode,
            proxy_cfg.url.as_deref(),
            Policy::none(),
            16,
            false,
        ) {
            Ok(c) => c,
            Err(err) if proxy_cfg.mode == ProxyMode::Custom => return Err(err),
            Err(_) => no_redirect_direct.clone(),
        };
        let lan_no_redirect_primary = match build_client(
            proxy_cfg.mode,
            proxy_cfg.url.as_deref(),
            Policy::none(),
            8,
            true,
        ) {
            Ok(c) => c,
            Err(err) if proxy_cfg.mode == ProxyMode::Custom => return Err(err),
            Err(_) => lan_no_redirect_direct.clone(),
        };

        Ok(Self {
            primary,
            direct_bypass,
            fresh_primary,
            fresh_direct,
            no_redirect_primary,
            no_redirect_direct,
            lan_no_redirect_primary,
            lan_no_redirect_direct,
            proxy_mode: proxy_cfg.mode,
        })
    }

    pub fn should_bypass_dead_local_proxy(&self, err: &reqwest::Error) -> bool {
        if self.proxy_mode != ProxyMode::AutoDetectAndBypassDeadLocal {
            return false;
        }
        if !err.is_connect() {
            return false;
        }

        let mut refused = false;
        let mut cursor: Option<&(dyn std::error::Error + 'static)> = Some(err);
        while let Some(e) = cursor {
            if let Some(io_err) = e.downcast_ref::<std::io::Error>()
                && (io_err.kind() == std::io::ErrorKind::ConnectionRefused
                    || io_err.raw_os_error() == Some(10061))
            {
                refused = true;
            }
            cursor = e.source();
        }

        let debug_lower = format!("{err:?}").to_ascii_lowercase();
        let mentions_local_or_proxy = debug_lower.contains("127.0.0.1")
            || debug_lower.contains("[::1]")
            || debug_lower.contains("localhost")
            || debug_lower.contains("proxy");

        if mentions_local_or_proxy
            && (refused || debug_lower.contains("refused") || debug_lower.contains("10061"))
        {
            return true;
        }

        let target_is_loopback = err
            .url()
            .and_then(|u| u.host_str())
            .is_some_and(|h| h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1" || h == "::1");
        refused && !target_is_loopback
    }
}

fn build_client(
    mode: ProxyMode,
    custom_url: Option<&str>,
    redirect_policy: Policy,
    pool_max_idle_per_host: usize,
    allow_private_lan: bool,
) -> AppResult<Client> {
    let mut builder = Client::builder()
        .user_agent(MORPHCRAFT_USER_AGENT)
        .connect_timeout(Duration::from_secs(12))
        .tcp_nodelay(true)
        .tcp_keepalive(Duration::from_secs(30))
        .pool_max_idle_per_host(pool_max_idle_per_host)
        .pool_idle_timeout(Duration::from_secs(45))
        .dns_resolver(Arc::new(SafeDnsResolver { allow_private_lan }))
        .redirect(redirect_policy);
    if pool_max_idle_per_host == 0 {
        builder = builder.http1_only();
    }

    match mode {
        ProxyMode::Direct => {
            builder = builder.no_proxy();
        }
        ProxyMode::Custom => {
            let raw = custom_url
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AppError::Validation("自定义代理模式已开启，但未填写代理地址。".to_string())
                })?;
            let proxy = Proxy::all(raw)
                .map_err(|e| AppError::Validation(format!("无效自定义代理地址 {raw}: {e}")))?;
            builder = builder.proxy(proxy);
        }
        ProxyMode::System | ProxyMode::AutoDetectAndBypassDeadLocal => {}
    }

    builder
        .build()
        .map_err(|e| AppError::Internal(format!("初始化 HTTP 客户端失败: {e}")))
}
