use std::time::Duration;

use core_types::{AppError, AppResult};
use reqwest::StatusCode;

use crate::breaker::PoolLease;
use crate::mirror::CandidateUrl;

use super::NetClient;
use super::transport::{is_captive_portal_html, parse_retry_after};
use super::verify::read_bounded_bytes;

impl NetClient {
    /// Fetches bounded binary bytes (e.g. small project avatars/icons) across ordered candidates
    /// (`MCIM` domestic mirror -> Official CDN fallback) with 700ms staggered hedged racing,
    /// dead-proxy bypass, and 429 pacing.
    pub async fn fetch_bounded_bytes_from_candidates(
        &self,
        candidates: &[CandidateUrl],
        max_bytes: usize,
        timeout: Duration,
    ) -> AppResult<Vec<u8>> {
        if candidates.is_empty() {
            return Err(AppError::Validation(
                "未提供有效的图标下载候选源".to_string(),
            ));
        }
        let ordered = self.order_candidates(candidates);
        let mut last_err = AppError::Network {
            context: "下载模组图标".to_string(),
            detail: "所有候选源均请求失败".to_string(),
        };

        let mut start_idx = 0usize;
        if ordered.len() >= 2
            && !self.gates.is_cooling_down(ordered[0].pool)
            && !self.gates.is_cooling_down(ordered[1].pool)
        {
            let cand_a = ordered[0].clone();
            let cand_b = ordered[1].clone();
            let lease_a = self.gates.acquire(cand_a.pool).await;
            let client_a = self.clone();
            let client_b = self.clone();
            let has_more = ordered.len() > 2;

            let mut fut_a = Box::pin(async move {
                client_a
                    .fetch_single_bounded_bytes_leased(lease_a, &cand_a, max_bytes, timeout)
                    .await
            });

            match tokio::time::timeout(Duration::from_millis(700), &mut fut_a).await {
                Ok(Ok(bytes)) => return Ok(bytes),
                Ok(Err(err_a)) => {
                    last_err = err_a;
                    start_idx = 1;
                }
                Err(_) => {
                    let mut fut_b = Box::pin(async move {
                        client_b
                            .fetch_single_bounded_bytes(&cand_b, max_bytes, timeout)
                            .await
                    });
                    tokio::select! {
                        res_a = &mut fut_a => {
                            if let Ok(bytes) = res_a {
                                return Ok(bytes);
                            }
                            match fut_b.await {
                                Ok(bytes) => return Ok(bytes),
                                Err(err_b) => last_err = err_b,
                            }
                        }
                        res_b = &mut fut_b => {
                            if let Ok(bytes) = res_b {
                                return Ok(bytes);
                            }
                            let grace = if has_more { Duration::from_secs(2) } else { timeout };
                            match tokio::time::timeout(grace, fut_a).await {
                                Ok(Ok(bytes)) => return Ok(bytes),
                                Ok(Err(err_a)) => last_err = err_a,
                                Err(_) => {
                                    if let Err(err_b) = res_b {
                                        last_err = err_b;
                                    }
                                }
                            }
                        }
                    }
                    start_idx = 2;
                }
            }
        }

        for cand in &ordered[start_idx..] {
            match self
                .fetch_single_bounded_bytes(cand, max_bytes, timeout)
                .await
            {
                Ok(bytes) => return Ok(bytes),
                Err(err) => last_err = err,
            }
        }

        Err(last_err)
    }

    async fn fetch_single_bounded_bytes(
        &self,
        cand: &CandidateUrl,
        max_bytes: usize,
        timeout: Duration,
    ) -> AppResult<Vec<u8>> {
        let lease = self.gates.acquire(cand.pool).await;
        self.fetch_single_bounded_bytes_leased(lease, cand, max_bytes, timeout)
            .await
    }

    async fn fetch_single_bounded_bytes_leased(
        &self,
        _lease: PoolLease,
        cand: &CandidateUrl,
        max_bytes: usize,
        timeout: Duration,
    ) -> AppResult<Vec<u8>> {
        let url = cand.url.clone();
        let resp = self
            .send_request_with_proxy_bypass_opts(
                false,
                false,
                timeout,
                &format!("GET {url}"),
                |client| client.get(&url),
            )
            .await
            .inspect_err(|_| {
                self.gates.record_transient_failure(cand.pool);
            })?;

        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            let retry_after = parse_retry_after(resp.headers());
            self.gates.record_rate_limited(cand.pool, retry_after);
            return Err(AppError::Network {
                context: format!("下载模组图标 ({url})"),
                detail: "HTTP 429 限流".to_string(),
            });
        }

        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            if code >= 500 || code == 408 {
                self.gates.record_transient_failure(cand.pool);
            }
            return Err(AppError::Network {
                context: format!("下载模组图标 ({url})"),
                detail: format!("HTTP {code}"),
            });
        }

        if is_captive_portal_html(resp.headers()) {
            self.gates.record_transient_failure(cand.pool);
            return Err(AppError::Network {
                context: format!("下载模组图标 ({url})"),
                detail: "检测到认证页 HTML 劫持".to_string(),
            });
        }

        let bytes = read_bounded_bytes(resp, max_bytes, timeout, &url)
            .await
            .inspect_err(|_| {
                self.gates.record_transient_failure(cand.pool);
            })?;
        self.gates.record_success(cand.pool);
        Ok(bytes)
    }
}
