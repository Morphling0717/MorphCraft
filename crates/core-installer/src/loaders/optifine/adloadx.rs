use std::time::Duration;

use core_net::{NetClient, bmclapi_optifine_mc_version};
use core_types::{AppError, AppResult};

/// Resolves a direct `https://optifine.net/downloadx?f=...&x=...` URL from `optifine.net/adloadx`
/// using `fetch_html_direct` (so `text/html` is not blocked by captive-portal JSON guards) and
/// `bmclapi_optifine_mc_version` (mapping `1.8 -> 1.8.0`, `1.9 -> 1.9.0`).
pub(super) async fn resolve_official_optifine_download_url(
    net: &NetClient,
    mc_version: &str,
    of_type: &str,
    of_patch: &str,
) -> AppResult<String> {
    let prefix = if of_patch.to_ascii_lowercase().starts_with("pre") {
        "preview_OptiFine"
    } else {
        "OptiFine"
    };
    let of_mc = bmclapi_optifine_mc_version(mc_version);
    let filename = format!("{prefix}_{of_mc}_{of_type}_{of_patch}.jar");
    let adload_url = format!("https://optifine.net/adloadx?f={filename}");
    let html = net
        .fetch_html_direct(&adload_url, Duration::from_secs(12))
        .await?;
    extract_optifine_adloadx_url(&html).ok_or_else(|| {
        AppError::Internal(format!(
            "未能从 OptiFine 官方页面 ({adload_url}) 解析出直链下载令牌"
        ))
    })
}

pub fn extract_optifine_adloadx_url(html: &str) -> Option<String> {
    let idx = html.find("downloadx?f=")?;
    let rest = &html[idx..];
    let end = rest
        .find(['\'', '"', '<', '>', ' ', '\r', '\n'])
        .unwrap_or(rest.len());
    let rel = rest[..end].replace("&amp;", "&");
    if rel.is_empty() {
        return None;
    }
    Some(format!("https://optifine.net/{rel}"))
}
