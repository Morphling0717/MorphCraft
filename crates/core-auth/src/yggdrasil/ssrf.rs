use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use core_net::{NetClient, is_dns_resolved_ip_safe, read_bounded_bytes};
use core_types::{AppError, AppResult};
use serde::de::DeserializeOwned;
use url::{Host, Url};

use super::{YGG_HTTP_TIMEOUT, YGG_MAX_BODY_BYTES, YGG_MAX_REDIRECT_HOPS};

/// Parses `authlib-injector:yggdrasil-server:<percent-encoded-url>` drag-and-drop URIs.
/// Uses `strip_prefix` rather than `split(':')` so unencoded `https://` works too.
pub fn parse_authlib_dnd_uri(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let payload = trimmed.strip_prefix("authlib-injector:yggdrasil-server:")?;
    let decoded = percent_decode(payload);
    if decoded.is_empty() {
        None
    } else {
        Some(decoded)
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex_str, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Normalizes a Yggdrasil API Root URL to strictly enforce `http(s)` and a single trailing `/`.
pub fn normalize_api_root(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation(
            "外置登录服务器地址不能为空".to_string(),
        ));
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };

    let mut parsed = Url::parse(&with_scheme)
        .map_err(|e| AppError::Validation(format!("皮肤站地址格式无效 ({trimmed}): {e}")))?;

    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return Err(AppError::Validation(format!(
            "安全拦截：外置登录仅支持 http/https 协议，拒绝 {}",
            parsed.scheme()
        )));
    }

    validate_yggdrasil_url_base(&parsed)?;

    parsed.set_query(None);
    parsed.set_fragment(None);
    let mut s = parsed.to_string();
    while s.ends_with('/') {
        s.pop();
    }
    s.push('/');
    Ok(s)
}

pub fn validate_yggdrasil_url_base(parsed: &Url) -> AppResult<()> {
    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return Err(AppError::Validation(format!(
            "安全拦截：仅支持 http/https 协议，拒绝 {}",
            parsed.scheme()
        )));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::Validation(
            "安全拦截：皮肤站地址不允许包含内嵌凭据 (user:pass@)".to_string(),
        ));
    }
    let Some(host) = parsed.host_str() else {
        return Err(AppError::Validation("皮肤站地址缺少有效主机名".to_string()));
    };
    if is_always_blocked_ssrf_host(host) {
        return Err(AppError::Validation(format!(
            "安全拦截：拒绝访问云元数据或链路本地保留地址 ({host})"
        )));
    }
    Ok(())
}

/// Checks whether two URLs share the exact same Web origin (`scheme`, `host`, `port_or_known_default`).
pub fn is_same_origin(a: &Url, b: &Url) -> bool {
    a.scheme().eq_ignore_ascii_case(b.scheme())
        && match (a.host_str(), b.host_str()) {
            (Some(ha), Some(hb)) => ha.eq_ignore_ascii_case(hb),
            _ => false,
        }
        && a.port_or_known_default() == b.port_or_known_default()
}

pub fn validate_redirect_hop(from_url: &Url, next_url: &Url) -> AppResult<()> {
    validate_yggdrasil_url_base(next_url)?;

    if from_url.scheme().eq_ignore_ascii_case("https")
        && !next_url.scheme().eq_ignore_ascii_case("https")
    {
        return Err(AppError::Validation(format!(
            "安全拦截：禁止外置登录从 HTTPS 降级重定向至明文 HTTP ({next_url})"
        )));
    }

    let same_origin = is_same_origin(from_url, next_url);
    if !same_origin {
        let next_host = next_url.host_str().unwrap_or_default();
        if is_private_or_loopback_host(next_host) {
            return Err(AppError::Validation(format!(
                "安全拦截：检测到跨域重定向至内网或本机回环地址 ({next_url})，已阻止 SSRF"
            )));
        }
        match next_url.host() {
            Some(Host::Ipv4(v4)) if !is_dns_resolved_ip_safe(IpAddr::V4(v4)) => {
                return Err(AppError::Validation(format!(
                    "安全拦截：检测到跨域重定向至非公网 IPv4 地址 ({next_url})，已阻止 SSRF"
                )));
            }
            Some(Host::Ipv6(v6)) if !is_dns_resolved_ip_safe(IpAddr::V6(v6)) => {
                return Err(AppError::Validation(format!(
                    "安全拦截：检测到跨域重定向至非公网 IPv6 地址 ({next_url})，已阻止 SSRF"
                )));
            }
            Some(Host::Domain(domain)) => {
                let norm = domain.trim_end_matches('.').to_ascii_lowercase();
                if norm == "localhost"
                    || norm.ends_with(".localhost")
                    || norm.ends_with(".local")
                    || norm.ends_with(".internal")
                {
                    return Err(AppError::Validation(format!(
                        "安全拦截：检测到跨域重定向至内网保留域名 ({next_url})，已阻止 SSRF"
                    )));
                }
                if let Ok(ip) = norm.parse::<IpAddr>()
                    && !is_dns_resolved_ip_safe(ip)
                {
                    return Err(AppError::Validation(format!(
                        "安全拦截：检测到跨域重定向至内网或受限 IP ({next_url})，已阻止 SSRF"
                    )));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Verifies that every DNS-resolved IP address of a cross-origin Yggdrasil redirect or ALI target
/// satisfies `core_net::is_dns_resolved_ip_safe` (strictly public Internet or Clash Fake-IP,
/// rejecting RFC1918 LAN, loopback, CGNAT, ULA, and link-local DNS-rebinding pivots).
pub fn validate_cross_origin_resolved_ips(target: &Url, ips: &[IpAddr]) -> AppResult<()> {
    if ips.is_empty() {
        return Err(AppError::Validation(format!(
            "安全拦截：跨域外置登录地址无法解析任何有效公网 IP ({target})"
        )));
    }
    for &ip in ips {
        if !is_dns_resolved_ip_safe(ip) {
            return Err(AppError::Validation(format!(
                "安全拦截：检测到跨域外置登录目标 ({target}) 解析至内网或受限地址 ({ip})，已阻止 DNS 重绑定 SSRF"
            )));
        }
    }
    Ok(())
}

pub(crate) async fn ensure_cross_origin_target_public_dns(target: &Url) -> AppResult<()> {
    match target.host() {
        Some(Host::Ipv4(v4)) => validate_cross_origin_resolved_ips(target, &[IpAddr::V4(v4)]),
        Some(Host::Ipv6(v6)) => validate_cross_origin_resolved_ips(target, &[IpAddr::V6(v6)]),
        Some(Host::Domain(domain)) => {
            let norm = domain.trim_end_matches('.');
            if let Ok(ip) = norm.parse::<IpAddr>() {
                return validate_cross_origin_resolved_ips(target, &[ip]);
            }
            let port = target.port_or_known_default().unwrap_or(443);
            let addrs =
                tokio::time::timeout(YGG_HTTP_TIMEOUT, tokio::net::lookup_host((norm, port)))
                    .await
                    .map_err(|_| AppError::Network {
                        context: format!("解析跨域外置登录域名 ({norm})"),
                        detail: "DNS 解析超时".to_string(),
                    })?
                    .map_err(|e| AppError::Network {
                        context: format!("解析跨域外置登录域名 ({norm})"),
                        detail: e.to_string(),
                    })?;
            let ips: Vec<IpAddr> = addrs.map(|sa| sa.ip()).collect();
            validate_cross_origin_resolved_ips(target, &ips)
        }
        None => Err(AppError::Validation(format!(
            "跨域外置登录地址缺少有效主机名 ({target})"
        ))),
    }
}

fn is_always_blocked_ssrf_host(host: &str) -> bool {
    let stripped = host
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if matches!(
        stripped.as_str(),
        "169.254.169.254"
            | "100.100.100.200"
            | "metadata.google.internal"
            | "metadata.goog"
            | "instance-data"
            | "fd00:ec2::254"
    ) {
        return true;
    }
    if let Ok(ip) = stripped.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => is_always_blocked_v4(v4),
            IpAddr::V6(v6) => {
                if let Some(mapped) = v6.to_ipv4_mapped() {
                    return is_always_blocked_v4(mapped);
                }
                let segs = v6.segments();
                if (segs[0..6] == [0, 0, 0, 0, 0, 0] && !v6.is_unspecified() && !v6.is_loopback())
                    || (segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2..6] == [0, 0, 0, 0])
                {
                    let embedded = Ipv4Addr::new(
                        (segs[6] >> 8) as u8,
                        (segs[6] & 0xff) as u8,
                        (segs[7] >> 8) as u8,
                        (segs[7] & 0xff) as u8,
                    );
                    return is_always_blocked_v4(embedded);
                }
                v6.is_unspecified()
                    || (segs[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
                    || v6 == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254)
            }
        };
    }
    false
}

fn is_always_blocked_v4(v4: Ipv4Addr) -> bool {
    let oct = v4.octets();
    v4.is_link_local() // 169.254.0.0/16
        || v4.is_unspecified() // 0.0.0.0
        || oct[0] == 0 // 0.0.0.0/8
        || v4 == Ipv4Addr::new(100, 100, 100, 200) // Alibaba Cloud IMDS
}

fn is_private_or_loopback_host(host: &str) -> bool {
    let stripped = host
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if stripped == "localhost"
        || stripped.ends_with(".localhost")
        || stripped.ends_with(".local")
        || stripped.ends_with(".internal")
    {
        return true;
    }
    if let Ok(ip) = stripped.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => is_private_or_loopback_v4(v4),
            IpAddr::V6(v6) => {
                if let Some(mapped) = v6.to_ipv4_mapped() {
                    return is_private_or_loopback_v4(mapped);
                }
                let segs = v6.segments();
                if (segs[0..6] == [0, 0, 0, 0, 0, 0] && !v6.is_unspecified())
                    || (segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2..6] == [0, 0, 0, 0])
                {
                    let embedded = Ipv4Addr::new(
                        (segs[6] >> 8) as u8,
                        (segs[6] & 0xff) as u8,
                        (segs[7] >> 8) as u8,
                        (segs[7] & 0xff) as u8,
                    );
                    return is_private_or_loopback_v4(embedded);
                }
                v6.is_loopback()
                    || v6.is_unspecified()
                    || (segs[0] & 0xfe00) == 0xfc00 // fc00::/7 ULA
                    || (segs[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
            }
        };
    }
    false
}

fn is_private_or_loopback_v4(v4: Ipv4Addr) -> bool {
    let oct = v4.octets();
    let is_cgnat = oct[0] == 100 && (oct[1] & 0xc0) == 64; // 100.64.0.0/10
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || oct[0] == 0
        || v4.is_broadcast()
        || v4.is_multicast()
        || is_cgnat
}

pub(crate) async fn fetch_with_ssrf_checked_redirects(
    net: &NetClient,
    start_url: &str,
) -> AppResult<(Url, reqwest::Response)> {
    fetch_with_ssrf_checked_redirects_opts(net, start_url, false).await
}

/// Fetches a URL stepping up to `YGG_MAX_REDIRECT_HOPS` redirects:
/// - Same-origin hops on user-configured campus/NAS Yggdrasil hosts may use LAN-permitted DNS;
/// - Any hop that crosses origins (`!is_same_origin`, or `crossed_origin == true`) is verified
///   against `is_dns_resolved_ip_safe` AND routed through the public-only `no_redirect` client,
///   blocking `https://evil.com -> https://192-168-1-1.sslip.io` DNS-rebinding/LAN-pivot SSRF.
pub(crate) async fn fetch_with_ssrf_checked_redirects_opts(
    net: &NetClient,
    start_url: &str,
    mut crossed_origin: bool,
) -> AppResult<(Url, reqwest::Response)> {
    let mut current = Url::parse(start_url)
        .map_err(|e| AppError::Validation(format!("无效 URL ({start_url}): {e}")))?;
    validate_yggdrasil_url_base(&current)?;

    for hop in 0..=YGG_MAX_REDIRECT_HOPS {
        if crossed_origin {
            ensure_cross_origin_target_public_dns(&current).await?;
        }
        let req_url = current.as_str().to_string();
        let resp = if crossed_origin {
            net.send_request_with_proxy_bypass(
                true,
                YGG_HTTP_TIMEOUT,
                &format!("连接外置登录服务器 ({req_url})"),
                |client| client.get(&req_url),
            )
            .await?
        } else {
            net.send_lan_permitted_request_with_proxy_bypass(
                YGG_HTTP_TIMEOUT,
                &format!("连接外置登录服务器 ({req_url})"),
                |client| client.get(&req_url),
            )
            .await?
        };

        if resp.status().is_redirection() {
            if hop == YGG_MAX_REDIRECT_HOPS {
                return Err(AppError::Validation(
                    "外置登录服务器重定向次数过多（超过 5 跳），已中止".to_string(),
                ));
            }
            let Some(loc) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok((current, resp));
            };
            let next = current
                .join(loc)
                .map_err(|e| AppError::Validation(format!("解析重定向地址失败 ({loc}): {e}")))?;
            validate_redirect_hop(&current, &next)?;
            if !is_same_origin(&current, &next) {
                crossed_origin = true;
                ensure_cross_origin_target_public_dns(&next).await?;
            }
            current = next;
            continue;
        }

        return Ok((current, resp));
    }

    Err(AppError::Validation("外置登录服务器重定向异常".to_string()))
}

/// Timeout- and size-bounded UTF-8 body reader backed by `core_net::read_bounded_bytes` so a
/// half-open skin server connection can never stall an active `AccountClaimGuard`.
pub async fn read_bounded_utf8(resp: reqwest::Response, url: &str) -> AppResult<String> {
    let bytes = read_bounded_bytes(resp, YGG_MAX_BODY_BYTES, YGG_HTTP_TIMEOUT, url).await?;
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

pub(crate) async fn read_bounded_utf8_with_limit(
    resp: reqwest::Response,
    max_bytes: usize,
    url: &str,
) -> AppResult<String> {
    let bytes = read_bounded_bytes(resp, max_bytes, YGG_HTTP_TIMEOUT, url).await?;
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

pub(crate) async fn read_ygg_json<T: DeserializeOwned>(
    resp: reqwest::Response,
    url: &str,
    ctx: &str,
) -> AppResult<T> {
    let bytes = read_bounded_bytes(resp, YGG_MAX_BODY_BYTES, YGG_HTTP_TIMEOUT, url).await?;
    serde_json::from_slice(&bytes).map_err(|e| AppError::Auth(format!("{ctx}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_https_to_http_downgrade_and_cross_origin_private_ips() {
        let https_src = Url::parse("https://skin.example.com/").unwrap();
        let http_same_host = Url::parse("http://skin.example.com/api/yggdrasil/").unwrap();
        let https_same_host = Url::parse("https://skin.example.com/api/yggdrasil/").unwrap();
        assert!(
            validate_redirect_hop(&https_src, &http_same_host).is_err(),
            "HTTPS -> HTTP downgrade must always be rejected"
        );
        assert!(validate_redirect_hop(&https_src, &https_same_host).is_ok());

        // Same-origin campus/NAS LAN server redirect is preserved
        let lan_root = Url::parse("http://192.168.1.50:8080/").unwrap();
        let lan_same = Url::parse("http://192.168.1.50:8080/api/yggdrasil/").unwrap();
        let lan_other_host = Url::parse("http://192.168.1.51:8080/api/yggdrasil/").unwrap();
        let lan_other_port = Url::parse("http://192.168.1.50:9090/api/yggdrasil/").unwrap();
        assert!(validate_redirect_hop(&lan_root, &lan_same).is_ok());
        assert!(validate_redirect_hop(&lan_root, &lan_other_host).is_err());
        assert!(validate_redirect_hop(&lan_root, &lan_other_port).is_err());

        // Cross-origin DNS resolution into RFC1918 / CGNAT / loopback / ULA (e.g. sslip.io) rejected
        let rebind_target = Url::parse("https://192-168-1-1.sslip.io/api/yggdrasil/").unwrap();
        for blocked_ip in [
            "192.168.1.1",
            "10.0.0.8",
            "172.16.5.4",
            "100.64.0.1",
            "127.0.0.1",
            "fd00::1",
        ] {
            let ip: IpAddr = blocked_ip.parse().unwrap();
            assert!(
                validate_cross_origin_resolved_ips(&rebind_target, &[ip]).is_err(),
                "cross-origin resolved private/restricted IP {ip} must be blocked"
            );
        }

        // Public IP and Clash Fake-IP (198.18.0.0/15) remain permitted for valid public cross-origin CDN/API
        assert!(
            validate_cross_origin_resolved_ips(&rebind_target, &["1.1.1.1".parse().unwrap()])
                .is_ok()
        );
        assert!(
            validate_cross_origin_resolved_ips(&rebind_target, &["198.18.0.10".parse().unwrap()])
                .is_ok()
        );
    }
}
