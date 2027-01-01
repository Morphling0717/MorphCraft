use core_db::{Database, YggdrasilServerRow};
use core_net::NetClient;
use core_types::{AppError, AppResult, unix_timestamp_ms};
use url::Url;

use super::YGG_MAX_METADATA_BYTES;
use super::ssrf::{
    ensure_cross_origin_target_public_dns, fetch_with_ssrf_checked_redirects,
    fetch_with_ssrf_checked_redirects_opts, is_same_origin, normalize_api_root,
    parse_authlib_dnd_uri, read_bounded_utf8_with_limit, validate_redirect_hop,
};

/// Discovers a Yggdrasil server via ALI (`X-Authlib-Injector-API-Location` header) with
/// hop-by-hop pre-request SSRF checks and timeout-bounded 256 KiB body cap, persists raw
/// metadata JSON for offline `prefetched` launches, and returns the saved row.
pub async fn discover_and_save_yggdrasil_server(
    net: &NetClient,
    db: &Database,
    user_input: &str,
) -> AppResult<YggdrasilServerRow> {
    let initial_url = parse_authlib_dnd_uri(user_input).unwrap_or_else(|| user_input.to_string());
    let normalized_start = normalize_api_root(&initial_url)?;
    let start_parsed = Url::parse(&normalized_start)
        .map_err(|e| AppError::Validation(format!("无效起始皮肤站地址: {e}")))?;

    let (landed_url, resp) = fetch_with_ssrf_checked_redirects(net, &normalized_start).await?;
    let mut final_url = normalize_api_root(landed_url.as_str())?;

    // Check ALI header (`X-Authlib-Injector-API-Location`)
    let raw_body = if let Some(ali_val) = resp
        .headers()
        .get("X-Authlib-Injector-API-Location")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let resolved = landed_url
            .join(ali_val)
            .map_err(|e| AppError::Auth(format!("解析 ALI 响应头失败 ({ali_val}): {e}")))?;
        validate_redirect_hop(&landed_url, &resolved)?;
        let ali_crossed_origin =
            !is_same_origin(&start_parsed, &landed_url) || !is_same_origin(&landed_url, &resolved);
        if ali_crossed_origin {
            ensure_cross_origin_target_public_dns(&resolved).await?;
        }
        let ali_start = normalize_api_root(resolved.as_str())?;
        let (ali_landed, ali_resp) =
            fetch_with_ssrf_checked_redirects_opts(net, &ali_start, ali_crossed_origin).await?;
        final_url = normalize_api_root(ali_landed.as_str())?;
        if !ali_resp.status().is_success() {
            return Err(AppError::Auth(format!(
                "皮肤站元数据接口返回 HTTP {}",
                ali_resp.status().as_u16()
            )));
        }
        read_bounded_utf8_with_limit(ali_resp, YGG_MAX_METADATA_BYTES, ali_landed.as_str()).await?
    } else {
        if !resp.status().is_success() {
            return Err(AppError::Auth(format!(
                "皮肤站返回 HTTP {}，且未发现 X-Authlib-Injector-API-Location 响应头",
                resp.status().as_u16()
            )));
        }
        read_bounded_utf8_with_limit(resp, YGG_MAX_METADATA_BYTES, landed_url.as_str()).await?
    };

    let meta_json: serde_json::Value = serde_json::from_str(&raw_body).map_err(|e| {
        AppError::Validation(format!(
            "该地址不是有效的 Yggdrasil API Root（JSON 解析失败: {e}）"
        ))
    })?;

    let server_name = meta_json
        .get("meta")
        .and_then(|m| m.get("serverName"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            Url::parse(&final_url)
                .ok()
                .and_then(|u| u.host_str().map(ToString::to_string))
                .unwrap_or_else(|| final_url.clone())
        });

    let non_email_login = meta_json
        .get("meta")
        .and_then(|m| m.get("feature.non_email_login"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let row = YggdrasilServerRow {
        api_root: final_url,
        server_name,
        raw_metadata_json: raw_body,
        non_email_login,
        updated_at: unix_timestamp_ms() as i64,
    };

    db.upsert_yggdrasil_server(&row).await?;
    Ok(row)
}
