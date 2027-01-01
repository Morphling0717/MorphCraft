use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use core_types::{AppError, AppResult};
use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use tokio::sync::broadcast;
use tracing::debug;

use crate::breaker::PoolLease;
use crate::mirror::{CandidateUrl, UpstreamPool, build_candidate_urls};

use super::NetClient;
use super::transport::{is_captive_portal_html, is_retryable_platform_error, parse_retry_after};
use super::types::{MAX_METADATA_RESPONSE_BYTES, MetadataVerdict};
use super::verify::read_bounded_bytes;

struct JsonSingleflightLeaderGuard {
    map: Arc<DashMap<String, broadcast::Sender<Result<Bytes, String>>>>,
    key: String,
    tx: broadcast::Sender<Result<Bytes, String>>,
    outcome: Option<Result<Bytes, String>>,
}

impl JsonSingleflightLeaderGuard {
    fn finish(mut self, outcome: Result<Bytes, String>) {
        self.outcome = Some(outcome);
    }
}

impl Drop for JsonSingleflightLeaderGuard {
    fn drop(&mut self) {
        self.map
            .remove_if(&self.key, |_, existing| existing.same_channel(&self.tx));
        if let Some(outcome) = self.outcome.take() {
            let _ = self.tx.send(outcome);
        }
    }
}

impl NetClient {
    /// Control-plane JSON fetch with Singleflight coalescing, staggered hedged fallback
    /// (350ms network hedge delay), and `StaleMirrorNotSynced` piercing.
    pub async fn fetch_json_with_verdict<T, F>(
        &self,
        official_url: &str,
        verdict_fn: F,
    ) -> AppResult<T>
    where
        T: DeserializeOwned + Send + 'static,
        F: Fn(&T) -> MetadataVerdict + Send + Sync + 'static,
    {
        let pref = self.mirror_preference();
        let candidates = build_candidate_urls(official_url, pref);
        let key = format!("{pref:?}|{official_url}");
        let verdict = Arc::new(verdict_fn);
        self.fetch_json_coalesced(key, &candidates, verdict, official_url)
            .await
    }

    pub async fn fetch_json<T: DeserializeOwned + Send + 'static>(
        &self,
        official_url: &str,
    ) -> AppResult<T> {
        self.fetch_json_with_verdict(official_url, |_| MetadataVerdict::Accept)
            .await
    }

    pub async fn fetch_json_from_candidates<T: DeserializeOwned + Send + 'static>(
        &self,
        candidates: &[CandidateUrl],
    ) -> AppResult<T> {
        fn accept_any<T>(_: &T) -> MetadataVerdict {
            MetadataVerdict::Accept
        }
        let mut key = String::from("cands");
        for c in candidates {
            key.push('|');
            key.push_str(&format!("{:?}:{}", c.pool, c.url));
        }
        let label = candidates
            .first()
            .map(|c| c.url.as_str())
            .unwrap_or("candidates");
        self.fetch_json_coalesced(key, candidates, Arc::new(accept_any::<T>), label)
            .await
    }

    async fn fetch_json_coalesced<T, F>(
        &self,
        key: String,
        candidates: &[CandidateUrl],
        verdict: Arc<F>,
        context_label: &str,
    ) -> AppResult<T>
    where
        T: DeserializeOwned + Send + 'static,
        F: Fn(&T) -> MetadataVerdict + Send + Sync + 'static,
    {
        if candidates.is_empty() {
            return Err(AppError::Validation(
                "未提供有效的元数据候选 URL".to_string(),
            ));
        }

        loop {
            enum SlotAction {
                Leader(JsonSingleflightLeaderGuard),
                Follower(broadcast::Receiver<Result<Bytes, String>>),
            }

            let action = match self.inflight_json.entry(key.clone()) {
                Entry::Occupied(occ) => SlotAction::Follower(occ.get().subscribe()),
                Entry::Vacant(vac) => {
                    let (tx, _rx) = broadcast::channel(4);
                    vac.insert(tx.clone());
                    SlotAction::Leader(JsonSingleflightLeaderGuard {
                        map: self.inflight_json.clone(),
                        key: key.clone(),
                        tx,
                        outcome: None,
                    })
                }
            };

            match action {
                SlotAction::Follower(mut rx) => match rx.recv().await {
                    Ok(Ok(raw_bytes)) => {
                        if let Ok(parsed) = serde_json::from_slice::<T>(&raw_bytes)
                            && matches!(verdict(&parsed), MetadataVerdict::Accept)
                        {
                            return Ok(parsed);
                        }
                        return self.fetch_json_candidates(candidates, verdict).await;
                    }
                    Ok(Err(detail)) => {
                        return Err(AppError::Network {
                            context: format!("拉取元数据 ({context_label})"),
                            detail,
                        });
                    }
                    Err(_) => {
                        // Leader dropped/canceled before finishing; retry election
                        continue;
                    }
                },
                SlotAction::Leader(guard) => {
                    match self
                        .fetch_json_candidates_with_bytes(candidates, verdict)
                        .await
                    {
                        Ok((parsed, raw_bytes)) => {
                            guard.finish(Ok(raw_bytes));
                            return Ok(parsed);
                        }
                        Err(err) => {
                            guard.finish(Err(err.to_string()));
                            return Err(err);
                        }
                    }
                }
            }
        }
    }

    /// Fetches an explicit HTML document directly (e.g. `optifine.net/adloadx`) without treating
    /// `Content-Type: text/html` as captive-portal hijacking.
    pub async fn fetch_html_direct(&self, url: &str, timeout: Duration) -> AppResult<String> {
        let _lease = self.gates.acquire(UpstreamPool::Official).await;
        let resp = self
            .send_with_dead_proxy_bypass_timeout_opts(url, false, false, false, Some(timeout))
            .await
            .inspect_err(|_| {
                self.gates.record_transient_failure(UpstreamPool::Official);
            })?;

        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            let retry_after = parse_retry_after(resp.headers());
            self.gates
                .record_rate_limited(UpstreamPool::Official, retry_after);
            return Err(AppError::Network {
                context: format!("请求网页 ({url})"),
                detail: "HTTP 429 限流".to_string(),
            });
        }

        if !resp.status().is_success() {
            let status = resp.status();
            if status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT {
                self.gates.record_transient_failure(UpstreamPool::Official);
            }
            return Err(AppError::Network {
                context: format!("请求网页 ({url})"),
                detail: format!("HTTP {}", status.as_u16()),
            });
        }

        let bytes = read_bounded_bytes(
            resp,
            MAX_METADATA_RESPONSE_BYTES,
            timeout.max(Duration::from_secs(10)),
            url,
        )
        .await
        .inspect_err(|_| {
            self.gates.record_transient_failure(UpstreamPool::Official);
        })?;

        self.gates.record_success(UpstreamPool::Official);
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Fetches a bounded UTF-8 text/HTML document (e.g. Tsinghua TUNA Adoptium directory index)
    /// across ordered candidates with dead-proxy bypass and retry on transient 5xx/network errors.
    pub async fn fetch_text_from_candidates(
        &self,
        candidates: &[CandidateUrl],
        timeout: Duration,
    ) -> AppResult<String> {
        if candidates.is_empty() {
            return Err(AppError::Validation(
                "未提供有效的文本请求候选源".to_string(),
            ));
        }
        let ordered = self.order_candidates(candidates);
        let max_attempts = if ordered.len() == 1 { 3 } else { 1 };
        let mut last_err = AppError::Network {
            context: "拉取文本页面".to_string(),
            detail: "所有候选源均失败".to_string(),
        };

        for cand in &ordered {
            for attempt in 0..max_attempts {
                let _lease = self.gates.acquire(cand.pool).await;
                let fresh_conn = attempt > 0;
                let resp = match self
                    .send_with_dead_proxy_bypass_timeout_opts(
                        &cand.url,
                        false,
                        fresh_conn,
                        false,
                        Some(timeout),
                    )
                    .await
                {
                    Ok(r) => r,
                    Err(err) => {
                        self.gates.record_transient_failure(cand.pool);
                        last_err = err;
                        if attempt + 1 < max_attempts {
                            tokio::time::sleep(Duration::from_millis(200 * (attempt as u64 + 1)))
                                .await;
                            continue;
                        }
                        break;
                    }
                };

                if !resp.status().is_success() {
                    let status = resp.status();
                    if status == StatusCode::TOO_MANY_REQUESTS {
                        self.gates
                            .record_rate_limited(cand.pool, parse_retry_after(resp.headers()));
                    } else if status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT {
                        self.gates.record_transient_failure(cand.pool);
                    }
                    last_err = AppError::Network {
                        context: format!("拉取文本 ({})", cand.url),
                        detail: format!("HTTP {}", status.as_u16()),
                    };
                    if (status.is_server_error()
                        || status == StatusCode::REQUEST_TIMEOUT
                        || status == StatusCode::TOO_MANY_REQUESTS)
                        && attempt + 1 < max_attempts
                    {
                        tokio::time::sleep(Duration::from_millis(200 * (attempt as u64 + 1))).await;
                        continue;
                    }
                    break;
                }

                match read_bounded_bytes(resp, MAX_METADATA_RESPONSE_BYTES, timeout, &cand.url)
                    .await
                {
                    Ok(bytes) => {
                        self.gates.record_success(cand.pool);
                        return Ok(String::from_utf8_lossy(&bytes).into_owned());
                    }
                    Err(err) => {
                        self.gates.record_transient_failure(cand.pool);
                        last_err = err;
                        if attempt + 1 < max_attempts {
                            tokio::time::sleep(Duration::from_millis(200 * (attempt as u64 + 1)))
                                .await;
                            continue;
                        }
                        break;
                    }
                }
            }
        }
        Err(last_err)
    }

    /// Fetches a small UTF-8 text payload (e.g. `.sha1` sidecar or metadata XML) with mirror failover,
    /// 8s response-header timeout, dead local proxy bypass, and pool health tracking.
    pub async fn fetch_text(&self, official_url: &str) -> AppResult<String> {
        let candidates = build_candidate_urls(official_url, self.mirror_preference());
        let ordered = self.order_candidates(&candidates);
        let mut last_err = AppError::Network {
            context: format!("请求文本资源 ({official_url})"),
            detail: "无可用候选源".to_string(),
        };
        for cand in ordered {
            let _lease = self.gates.acquire(cand.pool).await;
            match self
                .send_with_dead_proxy_bypass_timeout_opts(
                    &cand.url,
                    false,
                    false,
                    false,
                    Some(Duration::from_secs(8)),
                )
                .await
            {
                Ok(resp) if resp.status() == StatusCode::TOO_MANY_REQUESTS => {
                    let retry_after = parse_retry_after(resp.headers());
                    self.gates.record_rate_limited(cand.pool, retry_after);
                    last_err = AppError::Network {
                        context: format!("请求 {}", cand.url),
                        detail: "HTTP 429 限流".to_string(),
                    };
                }
                Ok(resp) if resp.status().is_success() => {
                    if is_captive_portal_html(resp.headers()) {
                        self.gates.record_transient_failure(cand.pool);
                        last_err = AppError::Network {
                            context: format!("请求 {}", cand.url),
                            detail: "检测到校园网/公共 Wi-Fi 认证页 HTML 劫持".to_string(),
                        };
                        continue;
                    }
                    match read_bounded_bytes(
                        resp,
                        MAX_METADATA_RESPONSE_BYTES,
                        Duration::from_secs(15),
                        &cand.url,
                    )
                    .await
                    {
                        Ok(bytes) => {
                            let txt = String::from_utf8(bytes).unwrap_or_else(|e| {
                                String::from_utf8_lossy(e.as_bytes()).into_owned()
                            });
                            self.gates.record_success(cand.pool);
                            return Ok(txt);
                        }
                        Err(err) => {
                            self.gates.record_transient_failure(cand.pool);
                            last_err = err;
                        }
                    }
                }
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT {
                        self.gates.record_transient_failure(cand.pool);
                    }
                    last_err = AppError::Network {
                        context: format!("请求 {}", cand.url),
                        detail: format!("HTTP {}", status.as_u16()),
                    };
                }
                Err(e) => {
                    self.gates.record_transient_failure(cand.pool);
                    last_err = e;
                }
            }
        }
        Err(last_err)
    }

    pub async fn fetch_json_candidates<T, F>(
        &self,
        candidates: &[CandidateUrl],
        verdict: Arc<F>,
    ) -> AppResult<T>
    where
        T: DeserializeOwned + Send + 'static,
        F: Fn(&T) -> MetadataVerdict + Send + Sync + 'static,
    {
        self.fetch_json_candidates_with_bytes(candidates, verdict)
            .await
            .map(|(parsed, _)| parsed)
    }

    async fn fetch_json_candidates_with_bytes<T, F>(
        &self,
        candidates: &[CandidateUrl],
        verdict: Arc<F>,
    ) -> AppResult<(T, Bytes)>
    where
        T: DeserializeOwned + Send + 'static,
        F: Fn(&T) -> MetadataVerdict + Send + Sync + 'static,
    {
        if candidates.is_empty() {
            return Err(AppError::Validation(
                "未提供有效的元数据候选 URL".to_string(),
            ));
        }

        let ordered = self.order_candidates(candidates);
        let mut last_err = AppError::Network {
            context: "拉取元数据清单".to_string(),
            detail: "所有元数据镜像源均请求失败".to_string(),
        };

        // Acquire the primary pool semaphore BEFORE starting the 350ms network hedge timer
        // so polite local pacing never triggers spurious backup hedges while queued locally.
        let mut fallback_start_idx = 0usize;
        if ordered.len() >= 2
            && !self.gates.is_cooling_down(ordered[0].pool)
            && !self.gates.is_cooling_down(ordered[1].pool)
        {
            let primary_cand = ordered[0].clone();
            let backup_cand = ordered[1].clone();
            let lease_a = self.gates.acquire(primary_cand.pool).await;
            let client_a = self.clone();
            let client_b = self.clone();
            let v_a = verdict.clone();
            let v_b = verdict.clone();
            let has_more = ordered.len() > 2;

            let mut fut_a = Box::pin(async move {
                client_a
                    .fetch_single_json_with_lease::<T, _>(
                        lease_a,
                        &primary_cand,
                        v_a.as_ref(),
                        false,
                    )
                    .await
            });

            match tokio::time::timeout(Duration::from_millis(350), &mut fut_a).await {
                Ok(Ok(val)) => return Ok(val),
                Ok(Err(first_err)) => {
                    debug!(error = %first_err, "Primary metadata fetch rejected; trying remaining candidates");
                    last_err = first_err;
                    fallback_start_idx = 1;
                }
                Err(_) => {
                    let mut fut_b = Box::pin(async move {
                        client_b
                            .fetch_single_json_opts::<T, _>(&backup_cand, v_b.as_ref(), false)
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
                            let grace = if has_more { Duration::from_secs(2) } else { Duration::from_secs(8) };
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
                    fallback_start_idx = 2;
                }
            }
        }

        let single_cand_retries = if ordered.len() == 1 { 3usize } else { 1usize };
        for cand in &ordered[fallback_start_idx..] {
            for attempt in 0..single_cand_retries {
                let fresh_conn = attempt > 0;
                match self
                    .fetch_single_json_opts::<T, _>(cand, verdict.as_ref(), fresh_conn)
                    .await
                {
                    Ok(val) => return Ok(val),
                    Err(err) => {
                        debug!(url = %cand.url, attempt, error = %err, "Metadata candidate failed");
                        let retryable = is_retryable_platform_error(&err);
                        last_err = err;
                        if retryable && attempt + 1 < single_cand_retries {
                            tokio::time::sleep(Duration::from_millis(200 * (attempt as u64 + 1)))
                                .await;
                            continue;
                        }
                        break;
                    }
                }
            }
        }
        Err(last_err)
    }

    async fn fetch_single_json_opts<T, F>(
        &self,
        cand: &CandidateUrl,
        verdict: &F,
        fresh_connection: bool,
    ) -> AppResult<(T, Bytes)>
    where
        T: DeserializeOwned,
        F: Fn(&T) -> MetadataVerdict,
    {
        let lease = self.gates.acquire(cand.pool).await;
        self.fetch_single_json_with_lease(lease, cand, verdict, fresh_connection)
            .await
    }

    async fn fetch_single_json_with_lease<T, F>(
        &self,
        _lease: PoolLease,
        cand: &CandidateUrl,
        verdict: &F,
        fresh_connection: bool,
    ) -> AppResult<(T, Bytes)>
    where
        T: DeserializeOwned,
        F: Fn(&T) -> MetadataVerdict,
    {
        let resp = self
            .send_with_dead_proxy_bypass_timeout_opts(
                &cand.url,
                false,
                fresh_connection,
                false,
                Some(Duration::from_secs(8)),
            )
            .await
            .inspect_err(|_| {
                self.gates.record_transient_failure(cand.pool);
            })?;

        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            let retry_after = parse_retry_after(resp.headers());
            self.gates.record_rate_limited(cand.pool, retry_after);
            return Err(AppError::Network {
                context: format!("请求元数据 ({})", cand.url),
                detail: "镜像源限流 HTTP 429".to_string(),
            });
        }

        if !resp.status().is_success() {
            let status = resp.status();
            if status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT {
                self.gates.record_transient_failure(cand.pool);
            }
            return Err(AppError::Network {
                context: format!("请求元数据 ({})", cand.url),
                detail: format!("HTTP {}", status.as_u16()),
            });
        }

        if is_captive_portal_html(resp.headers()) {
            self.gates.record_transient_failure(cand.pool);
            return Err(AppError::Network {
                context: format!("请求元数据 ({})", cand.url),
                detail: "检测到校园网/公共 Wi-Fi 认证页 HTML 劫持".to_string(),
            });
        }

        let bytes = Bytes::from(
            read_bounded_bytes(
                resp,
                MAX_METADATA_RESPONSE_BYTES,
                Duration::from_secs(20),
                &cand.url,
            )
            .await
            .inspect_err(|_| {
                self.gates.record_transient_failure(cand.pool);
            })?,
        );

        let parsed: T = serde_json::from_slice(&bytes).map_err(|e| {
            self.gates.record_transient_failure(cand.pool);
            AppError::Network {
                context: format!("解析元数据 JSON ({})", cand.url),
                detail: e.to_string(),
            }
        })?;

        match verdict(&parsed) {
            MetadataVerdict::Accept => {
                self.gates.record_success(cand.pool);
                Ok((parsed, bytes))
            }
            MetadataVerdict::StaleMirrorNotSynced => Err(AppError::Network {
                context: format!("镜像源暂未同步 ({})", cand.url),
                detail: "自动穿透至官方源".to_string(),
            }),
        }
    }
}
