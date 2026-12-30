use std::net::IpAddr;

use url::{Host, Url};

/// Validates that an untrusted modpack download URL is a public `https://` endpoint, blocking
/// `http://`, `file://`, credentials-in-URL, loopback, link-local, and RFC1918/ULA private IPs (SSRF).
pub fn is_safe_public_https_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw.trim()) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host() else {
        return false;
    };
    match host {
        Host::Domain(domain) => {
            let d = domain.trim_end_matches('.').to_ascii_lowercase();
            if d.is_empty()
                || d == "localhost"
                || d.ends_with(".localhost")
                || d.ends_with(".local")
                || d.ends_with(".internal")
            {
                return false;
            }
            if let Ok(ip) = d.parse::<IpAddr>() {
                return is_public_ip(ip);
            }
            true
        }
        Host::Ipv4(v4) => is_public_ip(IpAddr::V4(v4)),
        Host::Ipv6(v6) => is_public_ip(IpAddr::V6(v6)),
    }
}

pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let oct = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || oct[0] == 0
                || (oct[0] == 100 && (oct[1] & 0b1100_0000) == 64)
                || (oct[0] == 198 && (oct[1] & 0xfe) == 18)
                || oct[0] >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(mapped));
            }
            let seg = v6.segments();
            if seg[0..6] == [0, 0, 0, 0, 0, 0] && !v6.is_unspecified() && !v6.is_loopback() {
                let embedded = std::net::Ipv4Addr::new(
                    (seg[6] >> 8) as u8,
                    (seg[6] & 0xff) as u8,
                    (seg[7] >> 8) as u8,
                    (seg[7] & 0xff) as u8,
                );
                return is_public_ip(IpAddr::V4(embedded));
            }
            if seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2..6] == [0, 0, 0, 0] {
                let embedded = std::net::Ipv4Addr::new(
                    (seg[6] >> 8) as u8,
                    (seg[6] & 0xff) as u8,
                    (seg[7] >> 8) as u8,
                    (seg[7] & 0xff) as u8,
                );
                return is_public_ip(IpAddr::V4(embedded));
            }
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] == 0x2001 && seg[1] == 0x0db8)
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80)
        }
    }
}

/// Checks whether a DNS-resolved IP address for a public Internet hostname is safe to connect to.
/// Blocks loopback, unspecified, RFC1918 private LAN (`10/8`, `172.16/12`, `192.168/16`), CGNAT
/// (`100.64.0.0/10`, including Alibaba Cloud IMDS), IPv6 ULA (`fc00::/7`, including AWS IMDS),
/// and link-local addresses (defending against DNS rebinding such as `192-168-1-1.sslip.io`),
/// while intentionally ALLOWING `198.18.0.0/15` so Chinese users running Clash / Mihomo / Sing-box
/// TUN Fake-IP mode keep full connectivity.
pub fn is_dns_resolved_ip_safe(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let oct = v4.octets();
            let is_clash_fake_ip = oct[0] == 198 && (oct[1] & 0xfe) == 18;
            if is_clash_fake_ip {
                return true;
            }
            is_public_ip(IpAddr::V4(v4))
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_dns_resolved_ip_safe(IpAddr::V4(mapped));
            }
            let seg = v6.segments();
            if seg[0..6] == [0, 0, 0, 0, 0, 0] && !v6.is_unspecified() && !v6.is_loopback() {
                let embedded = std::net::Ipv4Addr::new(
                    (seg[6] >> 8) as u8,
                    (seg[6] & 0xff) as u8,
                    (seg[7] >> 8) as u8,
                    (seg[7] & 0xff) as u8,
                );
                return is_dns_resolved_ip_safe(IpAddr::V4(embedded));
            }
            if seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2..6] == [0, 0, 0, 0] {
                let embedded = std::net::Ipv4Addr::new(
                    (seg[6] >> 8) as u8,
                    (seg[6] & 0xff) as u8,
                    (seg[7] >> 8) as u8,
                    (seg[7] & 0xff) as u8,
                );
                return is_dns_resolved_ip_safe(IpAddr::V4(embedded));
            }
            is_public_ip(IpAddr::V6(v6))
        }
    }
}

/// DNS filter for user-configured self-hosted Yggdrasil skin servers: permits private LAN / campus
/// RFC1918 & ULA addresses + Clash Fake-IP while still blocking loopback, link-local, and cloud IMDS.
pub fn is_lan_permitted_dns_ip_safe(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let oct = v4.octets();
            let is_clash_fake_ip = oct[0] == 198 && (oct[1] & 0xfe) == 18;
            if is_clash_fake_ip {
                return true;
            }
            !(v4.is_loopback()
                || v4.is_unspecified()
                || oct[0] == 0
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || oct == [100, 100, 100, 200])
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_lan_permitted_dns_ip_safe(IpAddr::V4(mapped));
            }
            let seg = v6.segments();
            if seg[0..6] == [0, 0, 0, 0, 0, 0] && !v6.is_unspecified() && !v6.is_loopback() {
                let embedded = std::net::Ipv4Addr::new(
                    (seg[6] >> 8) as u8,
                    (seg[6] & 0xff) as u8,
                    (seg[7] >> 8) as u8,
                    (seg[7] & 0xff) as u8,
                );
                return is_lan_permitted_dns_ip_safe(IpAddr::V4(embedded));
            }
            if seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2..6] == [0, 0, 0, 0] {
                let embedded = std::net::Ipv4Addr::new(
                    (seg[6] >> 8) as u8,
                    (seg[6] & 0xff) as u8,
                    (seg[7] >> 8) as u8,
                    (seg[7] & 0xff) as u8,
                );
                return is_lan_permitted_dns_ip_safe(IpAddr::V4(embedded));
            }
            let is_aws_imds_v6 = seg == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xffc0) == 0xfe80
                || is_aws_imds_v6)
        }
    }
}

/// Validates a single HTTP redirect hop (`from -> target`) to prevent HTTPS-to-HTTP downgrade
/// and redirect-based SSRF into loopback, LAN, or cloud IMDS metadata services.
pub fn is_safe_redirect_hop(initial: &Url, target: &Url) -> bool {
    if !target.username().is_empty() || target.password().is_some() {
        return false;
    }
    if initial.scheme().eq_ignore_ascii_case("https") {
        return is_safe_public_https_url(target.as_str());
    }
    if !matches!(target.scheme(), "http" | "https") {
        return false;
    }
    let initial_host_public = url_host_is_public(initial);
    let target_host_public = url_host_is_public(target);
    let initial_is_loopback = url_host_is_loopback(initial);
    let target_is_loopback = url_host_is_loopback(target);

    if !initial_is_loopback && target_is_loopback {
        return false;
    }

    if let Some(host) = target.host() {
        match host {
            Host::Ipv4(v4) => {
                if is_always_blocked_http_v4(v4) {
                    return false;
                }
            }
            Host::Ipv6(v6) => {
                if is_always_blocked_http_v6(v6) {
                    return false;
                }
            }
            Host::Domain(d) => {
                let norm = d.trim_end_matches('.').to_ascii_lowercase();
                if matches!(
                    norm.as_str(),
                    "metadata.google.internal" | "metadata.goog" | "instance-data"
                ) {
                    return false;
                }
            }
        }
    }

    if initial_host_public && !target_host_public {
        return false;
    }
    true
}

fn is_always_blocked_http_v4(v4: std::net::Ipv4Addr) -> bool {
    let oct = v4.octets();
    v4.is_link_local() || v4.is_unspecified() || oct[0] == 0 || oct == [100, 100, 100, 200]
}

fn is_always_blocked_http_v6(v6: std::net::Ipv6Addr) -> bool {
    let seg = v6.segments();
    if v6.is_unspecified()
        || (seg[0] & 0xffc0) == 0xfe80
        || seg == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254]
    {
        return true;
    }
    if let Some(mapped) = v6.to_ipv4_mapped() {
        return is_always_blocked_http_v4(mapped);
    }
    if (seg[0..6] == [0, 0, 0, 0, 0, 0] && !v6.is_loopback())
        || (seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2..6] == [0, 0, 0, 0])
    {
        let embedded = std::net::Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        );
        return is_always_blocked_http_v4(embedded);
    }
    false
}

fn url_host_is_loopback(u: &Url) -> bool {
    let Some(host) = u.host() else {
        return false;
    };
    match host {
        Host::Domain(domain) => {
            let d = domain.trim_end_matches('.').to_ascii_lowercase();
            if d == "localhost" || d.ends_with(".localhost") {
                return true;
            }
            if let Ok(ip) = d.parse::<IpAddr>() {
                return ip_is_loopback_or_embedded_loopback(ip);
            }
            false
        }
        Host::Ipv4(v4) => v4.is_loopback(),
        Host::Ipv6(v6) => ip_is_loopback_or_embedded_loopback(IpAddr::V6(v6)),
    }
}

fn ip_is_loopback_or_embedded_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return mapped.is_loopback();
            }
            let seg = v6.segments();
            if (seg[0..6] == [0, 0, 0, 0, 0, 0] && !v6.is_unspecified())
                || (seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2..6] == [0, 0, 0, 0])
            {
                let embedded = std::net::Ipv4Addr::new(
                    (seg[6] >> 8) as u8,
                    (seg[6] & 0xff) as u8,
                    (seg[7] >> 8) as u8,
                    (seg[7] & 0xff) as u8,
                );
                return embedded.is_loopback();
            }
            false
        }
    }
}

fn url_host_is_public(u: &Url) -> bool {
    let Some(host) = u.host() else {
        return false;
    };
    match host {
        Host::Domain(domain) => {
            let d = domain.trim_end_matches('.').to_ascii_lowercase();
            if d.is_empty()
                || d == "localhost"
                || d.ends_with(".localhost")
                || d.ends_with(".local")
                || d.ends_with(".internal")
            {
                return false;
            }
            if let Ok(ip) = d.parse::<IpAddr>() {
                return is_public_ip(ip);
            }
            true
        }
        Host::Ipv4(v4) => is_public_ip(IpAddr::V4(v4)),
        Host::Ipv6(v6) => is_public_ip(IpAddr::V6(v6)),
    }
}
