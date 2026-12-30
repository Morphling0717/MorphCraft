use std::time::Duration;

use core_types::{AppError, AppResult, TaskNode};
use tracing::warn;

use super::NetClient;

impl NetClient {
    /// Executes an arbitrary HTTP request with dead-local-proxy direct bypass and timeout.
    /// Shared by `core-auth` (Microsoft OAuth/Xbox) and callers needing custom HTTP verbs/headers.
    pub async fn send_request_with_proxy_bypass<F>(
        &self,
        no_redirect: bool,
        timeout: Duration,
        context: &str,
        build_req: F,
    ) -> AppResult<reqwest::Response>
    where
        F: Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        self.send_request_with_proxy_bypass_opts(no_redirect, false, timeout, context, build_req)
            .await
    }

    /// Executes a no-redirect HTTP request using the dedicated client pair that permits private
    /// RFC1918/ULA DNS resolution for user-configured self-hosted campus/NAS Yggdrasil servers,
    /// while still blocking loopback, link-local, and cloud IMDS endpoints.
    pub async fn send_lan_permitted_request_with_proxy_bypass<F>(
        &self,
        timeout: Duration,
        context: &str,
        build_req: F,
    ) -> AppResult<reqwest::Response>
    where
        F: Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        let primary = &self.http.lan_no_redirect_primary;
        match tokio::time::timeout(timeout, build_req(primary).send()).await {
            Ok(Ok(resp)) => Ok(resp),
            Ok(Err(err)) if self.http.should_bypass_dead_local_proxy(&err) => {
                warn!(
                    context,
                    error = %err,
                    "Detected dead local proxy during LAN-permitted request; bypassing to direct connection"
                );
                let direct = &self.http.lan_no_redirect_direct;
                tokio::time::timeout(timeout, build_req(direct).send())
                    .await
                    .map_err(|_| AppError::Network {
                        context: context.to_string(),
                        detail: format!("直连请求超时 ({}s)", timeout.as_secs()),
                    })?
                    .map_err(|e| AppError::Network {
                        context: context.to_string(),
                        detail: format!("直连失败: {e}"),
                    })
            }
            Ok(Err(err)) => Err(AppError::Network {
                context: context.to_string(),
                detail: err.to_string(),
            }),
            Err(_) => Err(AppError::Network {
                context: context.to_string(),
                detail: format!("请求超时 ({}s)", timeout.as_secs()),
            }),
        }
    }

    pub(super) async fn send_request_with_proxy_bypass_opts<F>(
        &self,
        no_redirect: bool,
        fresh_connection: bool,
        timeout: Duration,
        context: &str,
        build_req: F,
    ) -> AppResult<reqwest::Response>
    where
        F: Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        let primary = if no_redirect {
            &self.http.no_redirect_primary
        } else if fresh_connection {
            &self.http.fresh_primary
        } else {
            &self.http.primary
        };
        match tokio::time::timeout(timeout, build_req(primary).send()).await {
            Ok(Ok(resp)) => Ok(resp),
            Ok(Err(err)) if self.http.should_bypass_dead_local_proxy(&err) => {
                warn!(
                    context,
                    error = %err,
                    "Detected dead local proxy during request; automatically bypassing to direct connection"
                );
                let direct = if no_redirect {
                    &self.http.no_redirect_direct
                } else if fresh_connection {
                    &self.http.fresh_direct
                } else {
                    &self.http.direct_bypass
                };
                tokio::time::timeout(timeout, build_req(direct).send())
                    .await
                    .map_err(|_| AppError::Network {
                        context: context.to_string(),
                        detail: format!("直连请求超时 ({}s)", timeout.as_secs()),
                    })?
                    .map_err(|e| AppError::Network {
                        context: context.to_string(),
                        detail: format!("直连失败: {e}"),
                    })
            }
            Ok(Err(err)) => Err(AppError::Network {
                context: context.to_string(),
                detail: err.to_string(),
            }),
            Err(_) => Err(AppError::Network {
                context: context.to_string(),
                detail: format!("请求超时 ({}s)", timeout.as_secs()),
            }),
        }
    }

    pub(super) async fn send_with_dead_proxy_bypass_cancellable_opts(
        &self,
        url: &str,
        no_redirect: bool,
        fresh_connection: bool,
        binary_identity_encoding: bool,
        progress: Option<(&TaskNode, Option<usize>)>,
    ) -> AppResult<reqwest::Response> {
        let fut = self.send_with_dead_proxy_bypass_timeout_opts(
            url,
            no_redirect,
            fresh_connection,
            binary_identity_encoding,
            Some(Duration::from_secs(15)),
        );
        if let Some((node, _)) = progress {
            let cancel = node.cancel_token();
            tokio::select! {
                biased;
                () = cancel.cancelled() => Err(AppError::Canceled),
                res = fut => res,
            }
        } else {
            fut.await
        }
    }

    pub(super) async fn send_with_dead_proxy_bypass_timeout_opts(
        &self,
        url: &str,
        no_redirect: bool,
        fresh_connection: bool,
        binary_identity_encoding: bool,
        header_timeout: Option<Duration>,
    ) -> AppResult<reqwest::Response> {
        let primary = if no_redirect {
            &self.http.no_redirect_primary
        } else if fresh_connection {
            &self.http.fresh_primary
        } else {
            &self.http.primary
        };

        match send_get_with_timeout_opts(
            primary,
            url,
            fresh_connection,
            binary_identity_encoding,
            header_timeout,
        )
        .await
        {
            Ok(resp) => Ok(resp),
            Err((Some(err), _)) if self.http.should_bypass_dead_local_proxy(&err) => {
                warn!(
                    url,
                    error = %err,
                    "Detected dead local proxy; automatically bypassing to direct connection"
                );
                let direct = if no_redirect {
                    &self.http.no_redirect_direct
                } else if fresh_connection {
                    &self.http.fresh_direct
                } else {
                    &self.http.direct_bypass
                };
                send_get_with_timeout_opts(
                    direct,
                    url,
                    fresh_connection,
                    binary_identity_encoding,
                    header_timeout,
                )
                .await
                .map_err(|(_, msg)| AppError::Network {
                    context: format!("直连请求 ({url})"),
                    detail: msg,
                })
            }
            Err((_, msg)) => Err(AppError::Network {
                context: format!("网络请求 ({url})"),
                detail: msg,
            }),
        }
    }
}

pub(super) async fn sleep_cancellable(
    dur: Duration,
    progress: Option<(&TaskNode, Option<usize>)>,
) -> AppResult<()> {
    if let Some((node, _)) = progress {
        let cancel = node.cancel_token();
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(AppError::Canceled),
            () = tokio::time::sleep(dur) => Ok(()),
        }
    } else {
        tokio::time::sleep(dur).await;
        Ok(())
    }
}

async fn send_get_with_timeout_opts(
    client: &reqwest::Client,
    url: &str,
    fresh_connection: bool,
    binary_identity_encoding: bool,
    header_timeout: Option<Duration>,
) -> Result<reqwest::Response, (Option<reqwest::Error>, String)> {
    let mut rb = client.get(url);
    if fresh_connection {
        rb = rb.header(reqwest::header::CONNECTION, "close");
    }
    if binary_identity_encoding {
        rb = rb.header(reqwest::header::ACCEPT_ENCODING, "identity");
    }
    let fut = rb.send();
    match header_timeout {
        Some(dur) => match tokio::time::timeout(dur, fut).await {
            Ok(Ok(resp)) => Ok(resp),
            Ok(Err(e)) => {
                let msg = format!("网络请求失败 ({url}): {e}");
                Err((Some(e), msg))
            }
            Err(_) => Err((
                None,
                format!("等待服务器响应头超时 ({}s, {url})", dur.as_secs()),
            )),
        },
        None => fut.await.map_err(|e| {
            let msg = format!("网络请求失败 ({url}): {e}");
            (Some(e), msg)
        }),
    }
}

pub(super) fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
}

pub(super) fn is_captive_portal_html(headers: &reqwest::header::HeaderMap) -> bool {
    headers
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"))
}

/// Returns true for transient network / Cloudflare / gateway errors (`5xx`, `520..=526`, `408`,
/// `429`, timeouts, resets, captive-portal flaps) that benefit from short retries on single-mirror
/// endpoints like key-free MCIM, while immediately failing deterministic client/redirect errors
/// (`3xx`, `400`, `401`, `403`, `404`, `405`, `422`).
pub(super) fn is_retryable_platform_error(err: &AppError) -> bool {
    let AppError::Network { detail, .. } = err else {
        return false;
    };
    let trimmed = detail.trim();
    if trimmed.starts_with("HTTP 3") {
        return false;
    }
    if trimmed.starts_with("HTTP 4") {
        return trimmed.starts_with("HTTP 408") || trimmed.starts_with("HTTP 429");
    }
    true
}
