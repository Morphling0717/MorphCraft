use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use core_types::{AppError, AppResult, StreamByteAccumulator, TaskNode};
use reqwest::StatusCode;
use tracing::{debug, warn};

use crate::mirror::{CandidateUrl, UpstreamPool};

use super::NetClient;
use super::transport::{
    is_captive_portal_html, is_retryable_platform_error, parse_retry_after, sleep_cancellable,
};
use super::types::{DownloadRequest, ExpectedHash};
use super::verify::{is_valid_sha1_hex, verify_file_sha1_async};

impl NetClient {
    pub(super) async fn download_file_inner(
        &self,
        req: &DownloadRequest,
        progress: Option<(&TaskNode, Option<usize>)>,
    ) -> AppResult<PathBuf> {
        if let Some(parent) = req.destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| AppError::io(format!("创建下载父目录 {}", parent.display()), e))?;
        }

        let ordered = self.order_candidates(&req.candidates);
        if ordered.is_empty() {
            return Err(AppError::Validation("下载请求缺少候选 URL".to_string()));
        }

        let mut last_err = AppError::Network {
            context: format!("下载 {}", req.destination.display()),
            detail: "所有下载源均失败".to_string(),
        };
        let mut retryable_mcim_rescue: Option<CandidateUrl> = None;
        for (idx, cand) in ordered.iter().enumerate() {
            if let Some((node, _)) = progress {
                node.checkpoint().await?;
            }
            let is_last_resort = idx + 1 == ordered.len();
            match self
                .attempt_single_download(cand, req, is_last_resort, progress)
                .await
            {
                Ok(()) => {
                    self.gates.record_success(cand.pool);
                    return Ok(req.destination.clone());
                }
                Err(AppError::Canceled) => return Err(AppError::Canceled),
                Err(err) => {
                    if cand.pool == UpstreamPool::Mcim
                        && !is_last_resort
                        && retryable_mcim_rescue.is_none()
                        && is_retryable_platform_error(&err)
                    {
                        retryable_mcim_rescue = Some(cand.clone());
                    }
                    warn!(
                        url = %cand.url,
                        pool = ?cand.pool,
                        error = %err,
                        "Download source failed; rotating to next candidate"
                    );
                    last_err = err;
                }
            }
        }

        if let Some(mcim_cand) = retryable_mcim_rescue {
            if let Some((node, _)) = progress {
                node.checkpoint().await?;
            }
            match self
                .attempt_single_download(&mcim_cand, req, true, progress)
                .await
            {
                Ok(()) => {
                    self.gates.record_success(mcim_cand.pool);
                    return Ok(req.destination.clone());
                }
                Err(AppError::Canceled) => return Err(AppError::Canceled),
                Err(err) => {
                    last_err = err;
                }
            }
        }

        Err(last_err)
    }

    async fn attempt_single_download(
        &self,
        cand: &CandidateUrl,
        req: &DownloadRequest,
        is_last_resort: bool,
        progress: Option<(&TaskNode, Option<usize>)>,
    ) -> AppResult<()> {
        let _lease = self.gates.acquire(cand.pool).await;

        if cand.pool == UpstreamPool::Bmclapi {
            return self
                .attempt_bmclapi_download(cand, req, is_last_resort, progress)
                .await;
        }

        let active_url = cand.url.clone();
        let resp = if cand.pool == UpstreamPool::Mcim {
            let max_mcim_attempts: u8 = if is_last_resort { 6 } else { 1 };
            let mut resolved_resp = None;
            let mut last_mcim_err: Option<AppError> = None;

            for attempt in 0..max_mcim_attempts {
                if let Some((node, _)) = progress {
                    node.checkpoint().await?;
                }
                let fresh_conn = is_last_resort || attempt > 0;
                match self
                    .send_with_dead_proxy_bypass_cancellable_opts(
                        &active_url,
                        false,
                        fresh_conn,
                        true,
                        progress,
                    )
                    .await
                {
                    Ok(r) => {
                        let status = r.status();
                        let retryable_status = status.is_server_error()
                            || matches!(status.as_u16(), 408 | 429 | 520..=526)
                            || is_captive_portal_html(r.headers());
                        if retryable_status && attempt + 1 < max_mcim_attempts {
                            warn!(
                                url = %active_url,
                                status = status.as_u16(),
                                attempt = attempt + 1,
                                "MCIM download hit transient upstream error; retrying on fresh HTTP/1.1 connection"
                            );
                            sleep_cancellable(
                                Duration::from_millis(150 * (1u64 << attempt.min(3))),
                                progress,
                            )
                            .await?;
                            continue;
                        }
                        resolved_resp = Some(r);
                        break;
                    }
                    Err(AppError::Canceled) => return Err(AppError::Canceled),
                    Err(err) => {
                        last_mcim_err = Some(err);
                        if attempt + 1 < max_mcim_attempts {
                            sleep_cancellable(
                                Duration::from_millis(150 * (1u64 << attempt.min(3))),
                                progress,
                            )
                            .await?;
                            continue;
                        }
                    }
                }
            }

            match resolved_resp {
                Some(r) => r,
                None => {
                    self.gates.record_transient_failure(cand.pool);
                    return Err(last_mcim_err.unwrap_or_else(|| AppError::Network {
                        context: format!("下载文件 ({active_url})"),
                        detail: "MCIM 镜像多次重试失败".to_string(),
                    }));
                }
            }
        } else {
            self.send_with_dead_proxy_bypass_cancellable_opts(
                &active_url,
                false,
                false,
                true,
                progress,
            )
            .await
            .inspect_err(|e| {
                if !matches!(e, AppError::Canceled) {
                    self.gates.record_transient_failure(cand.pool);
                }
            })?
        };

        self.validate_stream_and_commit(
            resp,
            cand.pool,
            &active_url,
            false,
            req.expected_hash.as_ref(),
            req,
            is_last_resort,
            progress,
        )
        .await
    }

    async fn attempt_bmclapi_download(
        &self,
        cand: &CandidateUrl,
        req: &DownloadRequest,
        is_last_resort: bool,
        progress: Option<(&TaskNode, Option<usize>)>,
    ) -> AppResult<()> {
        const MAX_EDGE_ATTEMPTS: u8 = 5;
        const MAX_QUARANTINE_SKIPS: u8 = 4;

        let mut edge_attempt: u8 = 0;
        let mut quarantine_skips: u8 = 0;
        let mut last_edge_err: Option<AppError> = None;

        while edge_attempt < MAX_EDGE_ATTEMPTS {
            if let Some((node, _)) = progress {
                node.checkpoint().await?;
            }
            if edge_attempt > 0 || quarantine_skips > 0 {
                self.gates.pace_control_hop(cand.pool).await;
            }

            let mut active_url = cand.url.clone();
            let mut hop_resp = None;
            let mut redirected_to_edge = false;
            let mut control_bound_hash: Option<ExpectedHash> = None;

            for hop in 0..3u8 {
                if hop > 0 {
                    self.gates.pace_control_hop(cand.pool).await;
                }
                let r = self
                    .send_with_dead_proxy_bypass_cancellable_opts(
                        &active_url,
                        true,
                        false,
                        true,
                        progress,
                    )
                    .await
                    .inspect_err(|e| {
                        if !matches!(e, AppError::Canceled) {
                            self.gates.record_transient_failure(cand.pool);
                        }
                    })?;

                if r.status() == StatusCode::TOO_MANY_REQUESTS {
                    let retry_after = parse_retry_after(r.headers());
                    self.gates.record_rate_limited(cand.pool, retry_after);
                    return Err(AppError::Network {
                        context: format!("BMCLAPI 限流 429 ({active_url})"),
                        detail: "Too Many Requests".to_string(),
                    });
                }

                // Extract & bind control-plane `x-bmclapi-hash` when no authoritative manifest hash exists.
                if req.expected_hash.is_none()
                    && let Some(bmcl_hash) = r
                        .headers()
                        .get("x-bmclapi-hash")
                        .and_then(|v| v.to_str().ok())
                        .map(|s| s.trim().to_ascii_lowercase())
                    && is_valid_sha1_hex(&bmcl_hash)
                {
                    if req.destination.is_file()
                        && verify_file_sha1_async(&req.destination, &bmcl_hash).await?
                    {
                        debug!(
                            path = %req.destination.display(),
                            hop,
                            "x-bmclapi-hash shortcut cache hit (zero edge connection)!"
                        );
                        if let Some((node, sub_idx)) = progress
                            && let Ok(meta) = fs::metadata(&req.destination)
                        {
                            let mut acc = StreamByteAccumulator::new(node, sub_idx);
                            acc.add(meta.len());
                            acc.flush();
                        }
                        return Ok(());
                    }
                    control_bound_hash = Some(ExpectedHash::Sha1(bmcl_hash));
                }

                if !r.status().is_redirection() {
                    hop_resp = Some(r);
                    break;
                }

                let Some(loc) = r
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                else {
                    hop_resp = Some(r);
                    break;
                };

                let prev_parsed = url::Url::parse(&active_url).ok();
                let next_parsed = prev_parsed
                    .as_ref()
                    .and_then(|base| base.join(loc).ok())
                    .or_else(|| url::Url::parse(loc).ok());

                let (Some(prev_u), Some(next_u)) = (prev_parsed.as_ref(), next_parsed.as_ref())
                else {
                    return Err(AppError::Network {
                        context: format!("BMCLAPI 重定向解析失败 ({active_url})"),
                        detail: format!("非法的重定向目标: {loc}"),
                    });
                };

                if !crate::mirror::is_safe_redirect_hop(prev_u, next_u) {
                    return Err(AppError::Network {
                        context: format!("BMCLAPI 重定向安全拦截 ({active_url})"),
                        detail: format!("不安全的重定向目标: {next_u}"),
                    });
                }

                let stays_on_control = is_same_control_host(Some(prev_u), Some(next_u));
                active_url = next_u.to_string();

                if stays_on_control && hop < 2 {
                    continue;
                }

                redirected_to_edge = true;
                break;
            }

            let effective_hash = req.expected_hash.as_ref().or(control_bound_hash.as_ref());

            if let Some(direct_resp) = hop_resp {
                return self
                    .validate_stream_and_commit(
                        direct_resp,
                        cand.pool,
                        &active_url,
                        false,
                        effective_hash,
                        req,
                        is_last_resort,
                        progress,
                    )
                    .await;
            }

            let edge_host = url::Url::parse(&active_url).ok().and_then(|u| {
                let h = u.host_str()?.to_ascii_lowercase();
                let p = u.port_or_known_default().unwrap_or(443);
                Some(format!("{h}:{p}"))
            });

            if redirected_to_edge
                && quarantine_skips < MAX_QUARANTINE_SKIPS
                && let Some(ref host) = edge_host
                && self.gates.is_edge_host_quarantined(host)
            {
                quarantine_skips += 1;
                debug!(
                    edge_host = %host,
                    quarantine_skips,
                    "Skipping quarantined dead BMCLAPI community edge in 0ms; rerolling"
                );
                continue;
            }

            let fresh_edge_conn = edge_attempt > 0;
            let edge_resp = match self
                .send_with_dead_proxy_bypass_cancellable_opts(
                    &active_url,
                    false,
                    fresh_edge_conn,
                    true,
                    progress,
                )
                .await
            {
                Ok(r) => r,
                Err(AppError::Canceled) => return Err(AppError::Canceled),
                Err(edge_err) => {
                    if let Some(ref host) = edge_host {
                        self.gates.record_edge_host_failure(host);
                    }
                    last_edge_err = Some(edge_err);
                    if edge_attempt + 1 < MAX_EDGE_ATTEMPTS {
                        warn!(
                            edge_url = %active_url,
                            attempt = edge_attempt + 1,
                            "BMCLAPI community edge connection failed; rerolling for a fresh domestic edge"
                        );
                        edge_attempt += 1;
                        continue;
                    }
                    break;
                }
            };

            let edge_attempt_is_last = is_last_resort && (edge_attempt + 1 >= MAX_EDGE_ATTEMPTS);
            match self
                .validate_stream_and_commit(
                    edge_resp,
                    cand.pool,
                    &active_url,
                    redirected_to_edge,
                    effective_hash,
                    req,
                    edge_attempt_is_last,
                    progress,
                )
                .await
            {
                Ok(()) => {
                    if redirected_to_edge && let Some(ref host) = edge_host {
                        self.gates.record_edge_host_success(host);
                    }
                    return Ok(());
                }
                Err(AppError::Canceled) => return Err(AppError::Canceled),
                Err(stream_err) => {
                    if redirected_to_edge {
                        if let Some(ref host) = edge_host {
                            self.gates.record_edge_host_failure(host);
                        }
                        last_edge_err = Some(stream_err);
                        if edge_attempt + 1 < MAX_EDGE_ATTEMPTS {
                            warn!(
                                edge_url = %active_url,
                                attempt = edge_attempt + 1,
                                "BMCLAPI community edge stream/verification failed; rerolling for a fresh domestic edge"
                            );
                            edge_attempt += 1;
                            continue;
                        }
                        break;
                    }
                    return Err(stream_err);
                }
            }
        }

        Err(last_edge_err.unwrap_or_else(|| AppError::Network {
            context: format!("BMCLAPI 边缘节点调度 ({})", cand.url),
            detail: format!("连续 {MAX_EDGE_ATTEMPTS} 次未获取有效国内边缘节点响应"),
        }))
    }
}

fn is_same_control_host(prev: Option<&url::Url>, next: Option<&url::Url>) -> bool {
    let Some(next_url) = next else {
        return false;
    };
    let next_host = next_url.host_str().map(str::to_ascii_lowercase);
    if next_host
        .as_deref()
        .is_some_and(|h| h == "bangbang93.com" || h.ends_with(".bangbang93.com"))
    {
        return true;
    }
    if let Some(prev_url) = prev {
        return prev_url.host_str() == next_url.host_str()
            && prev_url.port_or_known_default() == next_url.port_or_known_default();
    }
    false
}
