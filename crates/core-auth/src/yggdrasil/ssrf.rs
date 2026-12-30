use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use core_net::{NetClient, read_bounded_bytes};
use core_types::{AppError, AppResult};
use serde::de::DeserializeOwned;
use url::Url;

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

pub fn validate_redirect_hop(from_url: &Url, next_url: &Url) -> AppResult<()> {
    validate_yggdrasil_url_base(next_url)?;
    let next_host = next_url.host_str().unwrap_or_default();
    let from_host = from_url.host_str().unwrap_or_default();

    if is_private_or_loopback_host(next_host) {
        // Public origin redirecting into loopback/private LAN is ALWAYS SSRF.
        // Even a local self-hosted dev skin server may only redirect to its own exact host:port.
        let same_origin = from_host.eq_ignore_ascii_case(next_host)
            && from_url.port_or_known_default() == next_url.port_or_known_default();
        if !same_origin {
            return Err(AppError::Validation(format!(
                "安全拦截：检测到跨域重定向至内网或本机回环地址 ({next_url})，已阻止 SSRF"
            )));
        }
    }
    Ok(())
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
    if stripped == "localhost" || stripped.ends_with(".localhost") {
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

/// Fetches a URL using `lan_no_redirect` stepping up to `YGG_MAX_REDIRECT_HOPS` redirects,
/// permitting user-configured self-hosted campus/LAN RFC1918/ULA Yggdrasil hosts while
/// validating EVERY hop BEFORE sending any HTTP request (SSRF defense).
pub(crate) async fn fetch_with_ssrf_checked_redirects(
    net: &NetClient,
    start_url: &str,
) -> AppResult<(Url, reqwest::Response)> {
    let mut current = Url::parse(start_url)
        .map_err(|e| AppError::Validation(format!("无效 URL ({start_url}): {e}")))?;
    validate_yggdrasil_url_base(&current)?;

    for hop in 0..=YGG_MAX_REDIRECT_HOPS {
        let req_url = current.as_str().to_string();
        let resp = net
            .send_lan_permitted_request_with_proxy_bypass(
                YGG_HTTP_TIMEOUT,
                &format!("连接外置登录服务器 ({req_url})"),
                |client| client.get(&req_url),
            )
            .await?;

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
