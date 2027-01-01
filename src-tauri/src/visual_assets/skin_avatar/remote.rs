use std::net::IpAddr;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use core_auth::yggdrasil::ssrf::{validate_redirect_hop, validate_yggdrasil_url_base};
use core_db::AccountRow;
use core_net::NetClient;
use serde::Deserialize;
use url::{Host, Url};

use super::super::PNG_MAGIC;
use super::{infer_skin_png_is_slim, validate_skin_png_bytes};

pub(super) const MAX_SKIN_BYTES: usize = 512 * 1024;
const SKIN_IO_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_SKIN_REDIRECT_HOPS: usize = 3;

#[derive(Debug, Deserialize)]
struct SessionProfileResponse {
    #[serde(default)]
    properties: Vec<SessionProperty>,
}

#[derive(Debug, Deserialize)]
struct SessionProperty {
    name: String,
    value: String,
}

#[derive(Debug, Deserialize)]
struct DecodedTexturesPayload {
    textures: Option<TexturesMap>,
}

#[derive(Debug, Deserialize)]
struct TexturesMap {
    #[serde(rename = "SKIN")]
    skin: Option<SkinDescriptor>,
    #[serde(rename = "CAPE")]
    cape: Option<CapeDescriptor>,
}

#[derive(Debug, Deserialize)]
struct SkinDescriptor {
    url: String,
    metadata: Option<SkinMetadata>,
}

#[derive(Debug, Deserialize)]
struct CapeDescriptor {
    url: String,
}

#[derive(Debug, Deserialize)]
struct SkinMetadata {
    model: Option<String>,
}

pub(super) struct RemoteSkinBundle {
    pub skin_png: Vec<u8>,
    pub cape_png: Option<Vec<u8>>,
    pub slim: bool,
}

#[derive(Debug, Clone)]
pub(super) enum SkinRemoteOrigin {
    Microsoft,
    Yggdrasil { api_root: Url },
}

pub(super) fn is_allowed_microsoft_skin_host(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    h == "sessionserver.mojang.com"
        || h == "textures.minecraft.net"
        || h.ends_with(".mojang.com")
        || h.ends_with(".minecraft.net")
}

pub(super) fn validate_microsoft_skin_url(
    raw: &str,
    allow_official_texture_https_upgrade: bool,
) -> Option<Url> {
    let mut parsed = Url::parse(raw.trim()).ok()?;
    if allow_official_texture_https_upgrade
        && parsed.scheme() == "http"
        && parsed.port().is_none()
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.host_str().is_some_and(|h| {
            h.trim_end_matches('.')
                .eq_ignore_ascii_case("textures.minecraft.net")
        })
    {
        let _ = parsed.set_scheme("https");
    }
    if !core_net::is_safe_public_https_url(parsed.as_str()) {
        return None;
    }
    let host = parsed.host_str()?;
    if !is_allowed_microsoft_skin_host(host) {
        return None;
    }
    Some(parsed)
}

fn is_loopback_literal_host(url: &Url) -> bool {
    let Some(host) = url.host() else {
        return false;
    };
    match host {
        Host::Domain(d) => {
            let norm = d.trim_end_matches('.').to_ascii_lowercase();
            if norm == "localhost" || norm.ends_with(".localhost") {
                return true;
            }
            norm.parse::<IpAddr>().is_ok_and(|ip| match ip {
                IpAddr::V4(v4) => v4.is_loopback(),
                IpAddr::V6(v6) => {
                    v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|m| m.is_loopback())
                }
            })
        }
        Host::Ipv4(v4) => v4.is_loopback(),
        Host::Ipv6(v6) => v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|m| m.is_loopback()),
    }
}

pub(super) fn is_loopback_or_private_literal_host(url: &Url) -> bool {
    let Some(host) = url.host() else {
        return true;
    };
    match host {
        Host::Domain(d) => {
            let norm = d.trim_end_matches('.').to_ascii_lowercase();
            if norm.is_empty()
                || norm == "localhost"
                || norm.ends_with(".localhost")
                || norm.ends_with(".local")
                || norm.ends_with(".internal")
            {
                return true;
            }
            if let Ok(ip) = norm.parse::<IpAddr>() {
                return !core_net::is_public_ip(ip);
            }
            false
        }
        Host::Ipv4(v4) => !core_net::is_public_ip(IpAddr::V4(v4)),
        Host::Ipv6(v6) => !core_net::is_public_ip(IpAddr::V6(v6)),
    }
}

pub(super) fn validate_yggdrasil_target_url(api_root: &Url, target_raw: &str) -> Option<Url> {
    let parsed = Url::parse(target_raw.trim()).ok()?;
    validate_yggdrasil_url_base(&parsed).ok()?;

    let api_is_private_or_loopback = is_loopback_or_private_literal_host(api_root);
    if !api_is_private_or_loopback {
        if is_loopback_or_private_literal_host(&parsed) {
            return None;
        }
    } else if !is_loopback_literal_host(api_root) && is_loopback_literal_host(&parsed) {
        return None;
    }
    Some(parsed)
}

pub(super) fn build_session_profile_request(
    account: &AccountRow,
) -> Option<(String, SkinRemoteOrigin)> {
    let clean_uuid: String = account.uuid.chars().filter(|c| *c != '-').collect();
    if clean_uuid.is_empty() || !clean_uuid.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match account.account_type.as_str() {
        "microsoft" => Some((
            format!("https://sessionserver.mojang.com/session/minecraft/profile/{clean_uuid}"),
            SkinRemoteOrigin::Microsoft,
        )),
        "yggdrasil" => {
            let raw_root = account.yggdrasil_api_root.as_deref()?;
            let normalized = core_auth::normalize_api_root(raw_root).ok()?;
            let api_root = Url::parse(&normalized).ok()?;
            validate_yggdrasil_url_base(&api_root).ok()?;
            Some((
                format!(
                    "{}/sessionserver/session/minecraft/profile/{clean_uuid}",
                    normalized.trim_end_matches('/')
                ),
                SkinRemoteOrigin::Yggdrasil { api_root },
            ))
        }
        _ => None,
    }
}

async fn fetch_microsoft_endpoint_bytes(
    net: &NetClient,
    raw_url: &str,
    allow_texture_https_upgrade: bool,
) -> Option<Vec<u8>> {
    let mut current = validate_microsoft_skin_url(raw_url, allow_texture_https_upgrade)?;
    for hop in 0..=MAX_SKIN_REDIRECT_HOPS {
        let req_url = current.as_str().to_string();
        let resp = net
            .send_request_with_proxy_bypass(
                true,
                SKIN_IO_TIMEOUT,
                "获取官方正版皮肤档案",
                |client| client.get(&req_url),
            )
            .await
            .ok()?;

        if resp.status().is_redirection() {
            if hop == MAX_SKIN_REDIRECT_HOPS {
                return None;
            }
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())?;
            let joined = current.join(loc).ok()?;
            current = validate_microsoft_skin_url(joined.as_str(), false)?;
            continue;
        }
        if !resp.status().is_success() {
            return None;
        }
        return core_net::read_bounded_bytes(resp, MAX_SKIN_BYTES, SKIN_IO_TIMEOUT, "skin_avatar")
            .await
            .ok();
    }
    None
}

async fn fetch_yggdrasil_endpoint_bytes(
    net: &NetClient,
    api_root: &Url,
    raw_url: &str,
) -> Option<Vec<u8>> {
    let mut current = validate_yggdrasil_target_url(api_root, raw_url)?;
    let api_is_private_or_loopback = is_loopback_or_private_literal_host(api_root);

    for hop in 0..=MAX_SKIN_REDIRECT_HOPS {
        let req_url = current.as_str().to_string();
        let resp = if api_is_private_or_loopback {
            net.send_lan_permitted_request_with_proxy_bypass(
                SKIN_IO_TIMEOUT,
                "获取外置登录皮肤材质",
                |client| client.get(&req_url),
            )
            .await
            .ok()?
        } else {
            net.send_request_with_proxy_bypass(
                true,
                SKIN_IO_TIMEOUT,
                "获取外置登录皮肤材质",
                |client| client.get(&req_url),
            )
            .await
            .ok()?
        };

        if resp.status().is_redirection() {
            if hop == MAX_SKIN_REDIRECT_HOPS {
                return None;
            }
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())?;
            let next = current.join(loc).ok()?;
            validate_redirect_hop(&current, &next).ok()?;
            let validated_next = validate_yggdrasil_target_url(api_root, next.as_str())?;
            current = validated_next;
            continue;
        }
        if !resp.status().is_success() {
            return None;
        }
        return core_net::read_bounded_bytes(resp, MAX_SKIN_BYTES, SKIN_IO_TIMEOUT, "skin_avatar")
            .await
            .ok();
    }
    None
}

async fn fetch_skin_endpoint_bytes(
    net: &NetClient,
    raw_url: &str,
    origin: &SkinRemoteOrigin,
    allow_mojang_texture_https_upgrade: bool,
) -> Option<Vec<u8>> {
    match origin {
        SkinRemoteOrigin::Microsoft => {
            fetch_microsoft_endpoint_bytes(net, raw_url, allow_mojang_texture_https_upgrade).await
        }
        SkinRemoteOrigin::Yggdrasil { api_root } => {
            fetch_yggdrasil_endpoint_bytes(net, api_root, raw_url).await
        }
    }
}

async fn download_bounded_png(
    net: &NetClient,
    url: &str,
    origin: &SkinRemoteOrigin,
) -> Option<Vec<u8>> {
    let bytes = fetch_skin_endpoint_bytes(net, url, origin, true).await?;
    if bytes.len() < 64 || bytes.len() > MAX_SKIN_BYTES || !bytes.starts_with(PNG_MAGIC) {
        return None;
    }
    Some(bytes)
}

pub(super) async fn fetch_remote_skin_bundle(
    net: &NetClient,
    profile_url: &str,
    origin: &SkinRemoteOrigin,
) -> Option<RemoteSkinBundle> {
    let profile_bytes = fetch_skin_endpoint_bytes(net, profile_url, origin, false).await?;
    if profile_bytes.len() > MAX_SKIN_BYTES {
        return None;
    }

    let parsed: SessionProfileResponse = serde_json::from_slice(&profile_bytes).ok()?;
    let tex_prop = parsed
        .properties
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case("textures"))?;
    let tex_b64 = tex_prop.value.trim();
    if tex_b64.len() > MAX_SKIN_BYTES * 2 {
        return None;
    }
    let decoded_json = BASE64_STD.decode(tex_b64).ok()?;
    let payload: DecodedTexturesPayload = serde_json::from_slice(&decoded_json).ok()?;
    let textures = payload.textures?;
    let skin = textures.skin?;
    let metadata_slim = skin
        .metadata
        .and_then(|m| m.model)
        .is_some_and(|m| m.eq_ignore_ascii_case("slim"));

    let skin_png = download_bounded_png(net, &skin.url, origin).await?;
    validate_skin_png_bytes(&skin_png).ok()?;
    let slim = metadata_slim || infer_skin_png_is_slim(&skin_png);

    let cape_png = if let Some(cape) = textures.cape {
        download_bounded_png(net, &cape.url, origin).await
    } else {
        None
    };

    Some(RemoteSkinBundle {
        skin_png,
        cape_png,
        slim,
    })
}
