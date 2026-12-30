use std::time::Duration;

use core_types::{AppError, AppResult};
use reqwest::StatusCode;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tracing::debug;

use crate::breaker::PoolLease;
use crate::mirror::{CandidateUrl, UpstreamPool};

use super::NetClient;
use super::transport::{is_captive_portal_html, is_retryable_platform_error, parse_retry_after};
use super::types::{MAX_METADATA_RESPONSE_BYTES, RequestHeader};
use super::verify::read_bounded_bytes;

impl NetClient {
    /// GET JSON across ordered multi-source candidates with custom headers (supporting
    /// `official_only` secret isolation), 700ms staggered hedged racing when >= 2 candidates
    /// exist (measured strictly after primary semaphore acquisition), bounded transient retries,
    /// dead-proxy bypass, 429 pacing, and 16 MiB cap.
    pub async fn fetch_json_with_headers<T: DeserializeOwned + Send + 'static>(
        &self,
        candidates: &[CandidateUrl],
        headers: &[RequestHeader],
        timeout: Duration,
    ) -> AppResult<T> {
        if candidates.is_empty() {
            return Err(AppError::Validation(
                "未提供有效的 JSON 请求候选源".to_string(),
            ));
        }

        let max_attempts: usize = if candidates.len() == 1 { 10 } else { 4 };
        let mut last_err = AppError::Network {
            context: "拉取平台接口数据".to_string(),
            detail: "所有候选源均请求失败".to_string(),
        };

        for attempt in 0..max_attempts {
            let fresh_conn = attempt > 0;
            match self
                .fetch_json_with_headers_once::<T>(candidates, headers, timeout, fresh_conn)
                .await
            {
                Ok(val) => return Ok(val),
                Err(err) => {
                    let retryable = is_retryable_platform_error(&err);
                    last_err = err;
                    if !retryable || attempt + 1 >= max_attempts {
                        break;
                    }
                    let backoff_ms = (200u64.saturating_mul((attempt as u64) + 1)).min(900);
                    debug!(
                        attempt = attempt + 1,
                        max_attempts,
                        backoff_ms,
                        error = %last_err,
                        "Transient platform GET JSON failure; retrying on fresh TCP connection"
                    );
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                }
            }
        }

        Err(last_err)
    }

    async fn fetch_json_with_headers_once<T: DeserializeOwned + Send + 'static>(
        &self,
        candidates: &[CandidateUrl],
        headers: &[RequestHeader],
        timeout: Duration,
        fresh_connection: bool,
    ) -> AppResult<T> {
        let ordered = self.order_candidates(candidates);
        let mut last_err = AppError::Network {
            context: "拉取平台接口数据".to_string(),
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
            let hdrs_a = headers.to_vec();
            let hdrs_b = headers.to_vec();
            let client_a = self.clone();
            let client_b = self.clone();
            let has_more = ordered.len() > 2;

            let mut fut_a = Box::pin(async move {
                client_a
                    .fetch_single_json_with_headers_leased::<T>(
                        lease_a,
                        &cand_a,
                        &hdrs_a,
                        timeout,
                        fresh_connection,
                    )
                    .await
            });

            match tokio::time::timeout(Duration::from_millis(700), &mut fut_a).await {
                Ok(Ok(val)) => return Ok(val),
                Ok(Err(err_a)) => {
                    debug!(error = %err_a, "Primary platform GET failed; trying remaining candidates");
                    last_err = err_a;
                    start_idx = 1;
                }
                Err(_) => {
                    let mut fut_b = Box::pin(async move {
                        client_b
                            .fetch_single_json_with_headers::<T>(
                                &cand_b,
                                &hdrs_b,
                                timeout,
                                fresh_connection,
                            )
                            .await
                    });
                    tokio::select! {
                        res_a = &mut fut_a => {
                            if let Ok(val) = res_a {
                                return Ok(val);
                            }
                            match fut_b.await {
                                Ok(val) => return Ok(val),
                                Err(err_b) => last_err = err_b,
                            }
                        }
                        res_b = &mut fut_b => {
                            if let Ok(val) = res_b {
                                return Ok(val);
                            }
                            let grace = if has_more { Duration::from_secs(2) } else { timeout };
                            match tokio::time::timeout(grace, fut_a).await {
                                Ok(Ok(val)) => return Ok(val),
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
                .fetch_single_json_with_headers::<T>(cand, headers, timeout, fresh_connection)
                .await
            {
                Ok(val) => return Ok(val),
                Err(err) => {
                    debug!(url = %cand.url, error = %err, "GET JSON candidate failed");
                    last_err = err;
                }
            }
        }

        Err(last_err)
    }

    async fn fetch_single_json_with_headers<T: DeserializeOwned + Send + 'static>(
        &self,
        cand: &CandidateUrl,
        headers: &[RequestHeader],
        timeout: Duration,
        fresh_connection: bool,
    ) -> AppResult<T> {
        let lease = self.gates.acquire(cand.pool).await;
        self.fetch_single_json_with_headers_leased(lease, cand, headers, timeout, fresh_connection)
            .await
    }

    async fn fetch_single_json_with_headers_leased<T: DeserializeOwned + Send + 'static>(
        &self,
        _lease: PoolLease,
        cand: &CandidateUrl,
        headers: &[RequestHeader],
        timeout: Duration,
        fresh_connection: bool,
    ) -> AppResult<T> {
        let url = cand.url.clone();
        let pool = cand.pool;
        let carries_secret =
            pool == UpstreamPool::Official && headers.iter().any(|h| h.official_only);
        let resp_res = self
            .send_request_with_proxy_bypass_opts(
                carries_secret,
                fresh_connection,
                timeout,
                &format!("GET {url}"),
                |client| {
                    let mut req = client.get(&url);
                    for h in headers {
                        if !h.official_only || pool == UpstreamPool::Official {
                            req = req.header(&h.name, &h.value);
                        }
                    }
                    if fresh_connection {
                        req = req.header(reqwest::header::CONNECTION, "close");
                    }
                    req
                },
            )
            .await;

        self.decode_platform_json_response::<T>(resp_res, cand, timeout)
            .await
    }

    /// POST JSON across ordered multi-source candidates with custom headers, bounded fresh-TCP
    /// transient retries (surviving TencentEdgeOne/Cloudflare 522/502/504 origin timeouts on
    /// key-free MCIM batch queries), dead-proxy bypass, pool gate tracking, and bounded decoding.
    pub async fn post_json_candidates<B, T>(
        &self,
        candidates: &[CandidateUrl],
        body: &B,
        headers: &[RequestHeader],
        timeout: Duration,
    ) -> AppResult<T>
    where
        B: Serialize + Sync,
        T: DeserializeOwned + Send + 'static,
    {
        if candidates.is_empty() {
            return Err(AppError::Validation("未提供有效的 POST 候选源".to_string()));
        }
        let payload = serde_json::to_vec(body)?;
        let max_attempts: usize = if candidates.len() == 1 { 14 } else { 4 };
        let mut last_err = AppError::Network {
            context: "提交平台批量查询".to_string(),
            detail: "所有候选源均请求失败".to_string(),
        };

        for attempt in 0..max_attempts {
            let fresh_conn = attempt > 0;
            let ordered = self.order_candidates(candidates);
            let mut any_retryable = false;

            for cand in ordered {
                let _lease = self.gates.acquire(cand.pool).await;
                let url = cand.url.clone();
                let pool = cand.pool;
                let body_bytes = payload.clone();
                let carries_secret =
                    pool == UpstreamPool::Official && headers.iter().any(|h| h.official_only);
                let resp_res = self
                    .send_request_with_proxy_bypass_opts(
                        carries_secret,
                        fresh_conn,
                        timeout,
                        &format!("POST {url}"),
                        |client| {
                            let mut req = client
                                .post(&url)
                                .header(reqwest::header::CONTENT_TYPE, "application/json")
                                .body(body_bytes.clone());
                            for h in headers {
                                if !h.official_only || pool == UpstreamPool::Official {
                                    req = req.header(&h.name, &h.value);
                                }
                            }
                            if fresh_conn {
                                req = req.header(reqwest::header::CONNECTION, "close");
                            }
                            req
                        },
                    )
                    .await;

                match self
                    .decode_platform_json_response::<T>(resp_res, &cand, timeout)
                    .await
                {
                    Ok(val) => return Ok(val),
                    Err(err) => {
                        if is_retryable_platform_error(&err) {
                            any_retryable = true;
                        }
                        debug!(url = %cand.url, attempt = attempt + 1, error = %err, "POST JSON candidate failed");
                        last_err = err;
                    }
                }
            }

            if !any_retryable || attempt + 1 >= max_attempts {
                break;
            }
            let backoff_ms = (200u64.saturating_mul((attempt as u64) + 1)).min(900);
            debug!(
                attempt = attempt + 1,
                max_attempts,
                backoff_ms,
                error = %last_err,
                "Transient platform POST JSON failure; retrying on fresh TCP connection"
            );
            tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
        }

        Err(last_err)
    }

    async fn decode_platform_json_response<T: DeserializeOwned>(
        &self,
        resp_res: AppResult<reqwest::Response>,
        cand: &CandidateUrl,
        timeout: Duration,
    ) -> AppResult<T> {
        let resp = resp_res.inspect_err(|_| {
            self.gates.record_transient_failure(cand.pool);
        })?;

        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            let retry_after = parse_retry_after(resp.headers());
            self.gates.record_rate_limited(cand.pool, retry_after);
            return Err(AppError::Network {
                context: format!("请求平台接口 ({})", cand.url),
                detail: "HTTP 429 限流".to_string(),
            });
        }

        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            if code >= 500 || code == 408 {
                self.gates.record_transient_failure(cand.pool);
            }
            return Err(AppError::Network {
                context: format!("请求平台接口 ({})", cand.url),
                detail: format!("HTTP {code}"),
            });
        }

        if is_captive_portal_html(resp.headers()) {
            self.gates.record_transient_failure(cand.pool);
            return Err(AppError::Network {
                context: format!("请求平台接口 ({})", cand.url),
                detail: "检测到校园网/公共 Wi-Fi 认证页 HTML 劫持".to_string(),
            });
        }

        let bytes = read_bounded_bytes(
            resp,
            MAX_METADATA_RESPONSE_BYTES,
            timeout.max(Duration::from_secs(10)),
            &cand.url,
        )
        .await
        .inspect_err(|_| {
            self.gates.record_transient_failure(cand.pool);
        })?;

        let parsed: T = serde_json::from_slice(&bytes).map_err(|e| {
            self.gates.record_transient_failure(cand.pool);
            AppError::Network {
                context: format!("解析平台 JSON ({})", cand.url),
                detail: e.to_string(),
            }
        })?;

        self.gates.record_success(cand.pool);
        Ok(parsed)
    }
}
