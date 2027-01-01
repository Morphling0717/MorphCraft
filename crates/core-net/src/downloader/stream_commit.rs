use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::time::Instant;

use bytes::BytesMut;
use core_types::{AppError, AppResult, StreamByteAccumulator, TaskNode};
use futures_util::StreamExt;
use reqwest::StatusCode;
use sha1::{Digest as _, Sha1};
use sha2::{Sha256, Sha512};
use uuid::Uuid;

use crate::mirror::UpstreamPool;
use crate::stall_reader::StallGuard;

use super::NetClient;
use super::transport::{is_captive_portal_html, parse_retry_after};
use super::types::{
    DownloadRequest, ExpectedHash, IN_MEMORY_FAST_PATH_MAX_BYTES, MAX_UNBOUNDED_DOWNLOAD_BYTES,
};
use super::verify::{atomic_rename_with_backoff_async, atomic_write_bytes_async};

pub(super) struct TempFileGuard {
    path: Option<PathBuf>,
}

impl TempFileGuard {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    pub(super) fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = fs::remove_file(path);
        }
    }
}

impl NetClient {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn validate_stream_and_commit(
        &self,
        resp: reqwest::Response,
        pool: UpstreamPool,
        active_url: &str,
        is_on_community_edge: bool,
        effective_hash: Option<&ExpectedHash>,
        req: &DownloadRequest,
        is_last_resort: bool,
        progress: Option<(&TaskNode, Option<usize>)>,
    ) -> AppResult<()> {
        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            if !is_on_community_edge {
                let retry_after = parse_retry_after(resp.headers());
                self.gates.record_rate_limited(pool, retry_after);
            }
            return Err(AppError::Network {
                context: format!("下载源限流 ({active_url})"),
                detail: "HTTP 429 Too Many Requests".to_string(),
            });
        }

        if !resp.status().is_success() {
            let status = resp.status();
            if !is_on_community_edge
                && (status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT)
            {
                self.gates.record_transient_failure(pool);
            }
            return Err(AppError::Network {
                context: format!("下载文件 ({active_url})"),
                detail: format!("HTTP {}", status.as_u16()),
            });
        }

        if is_captive_portal_html(resp.headers()) {
            if !is_on_community_edge {
                self.gates.record_transient_failure(pool);
            }
            return Err(AppError::Network {
                context: format!("下载文件 ({active_url})"),
                detail: "检测到校园网门户/HTML 劫持响应".to_string(),
            });
        }

        let mut accumulator = progress.map(|(node, sub)| StreamByteAccumulator::new(node, sub));
        let stream_res = self
            .stream_verify_and_write_body(
                resp,
                pool,
                active_url,
                is_on_community_edge,
                effective_hash,
                req,
                is_last_resort,
                progress,
                &mut accumulator,
            )
            .await;

        if stream_res.is_err()
            && let Some(acc) = accumulator.as_mut()
        {
            acc.rollback();
        }
        stream_res
    }

    #[allow(clippy::too_many_arguments)]
    async fn stream_verify_and_write_body(
        &self,
        resp: reqwest::Response,
        pool: UpstreamPool,
        active_url: &str,
        is_on_community_edge: bool,
        effective_hash: Option<&ExpectedHash>,
        req: &DownloadRequest,
        is_last_resort: bool,
        progress: Option<(&TaskNode, Option<usize>)>,
        accumulator: &mut Option<StreamByteAccumulator<'_>>,
    ) -> AppResult<()> {
        let content_len = resp.content_length().or(req.expected_size);
        let max_allowed_bytes = req
            .expected_size
            .unwrap_or(MAX_UNBOUNDED_DOWNLOAD_BYTES)
            .saturating_add(1);
        let use_in_memory = content_len.is_some_and(|len| len <= IN_MEMORY_FAST_PATH_MAX_BYTES);

        let mut stall_guard = StallGuard::new(is_last_resort, req.is_long_tail);
        if let Some((win, min_bps)) = self.test_stall_override {
            stall_guard = stall_guard.with_test_threshold(win, min_bps);
        }

        let mut sha1_hasher = matches!(effective_hash, Some(ExpectedHash::Sha1(_))).then(Sha1::new);
        let mut sha256_hasher =
            matches!(effective_hash, Some(ExpectedHash::Sha256(_))).then(Sha256::new);
        let mut sha512_hasher =
            matches!(effective_hash, Some(ExpectedHash::Sha512(_))).then(Sha512::new);

        let mut in_mem = if use_in_memory {
            Some(BytesMut::with_capacity(
                content_len.unwrap_or(64 * 1024) as usize
            ))
        } else {
            None
        };

        let mut tmp_file_handle: Option<(PathBuf, BufWriter<File>, TempFileGuard)> =
            if !use_in_memory {
                let tmp_path = req.destination.with_file_name(format!(
                    ".{}.{}.part",
                    req.destination
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("dl"),
                    Uuid::now_v7()
                ));
                let file = File::create(&tmp_path)
                    .map_err(|e| AppError::io(format!("创建临时分片 {}", tmp_path.display()), e))?;
                let guard = TempFileGuard::new(tmp_path.clone());
                Some((tmp_path, BufWriter::with_capacity(128 * 1024, file), guard))
            } else {
                None
            };

        let mut received_total = 0u64;
        let mut stream = resp.bytes_stream();

        loop {
            if let Some((node, _)) = progress {
                node.checkpoint().await?;
            }

            let read_timeout = stall_guard.chunk_read_timeout();
            let t0 = Instant::now();
            let next_item = if let Some((node, _)) = progress {
                let cancel = node.cancel_token();
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(AppError::Canceled),
                    res = tokio::time::timeout(read_timeout, stream.next()) => res,
                }
            } else {
                tokio::time::timeout(read_timeout, stream.next()).await
            };
            let net_dt = t0.elapsed();

            let Some(chunk_res) = next_item.map_err(|_| {
                if !is_on_community_edge {
                    self.gates.record_transient_failure(pool);
                }
                AppError::Network {
                    context: format!("下载文件 ({active_url})"),
                    detail: "下载读取超时".to_string(),
                }
            })?
            else {
                break;
            };

            let chunk = chunk_res.map_err(|e| {
                if !is_on_community_edge {
                    self.gates.record_transient_failure(pool);
                }
                AppError::Network {
                    context: format!("下载文件 ({active_url})"),
                    detail: format!("读取响应流中断: {e}"),
                }
            })?;

            let len = chunk.len() as u64;
            received_total = received_total.saturating_add(len);
            if received_total >= max_allowed_bytes
                || (in_mem.is_some() && received_total > IN_MEMORY_FAST_PATH_MAX_BYTES)
            {
                if !is_on_community_edge {
                    self.gates.record_transient_failure(pool);
                }
                return Err(AppError::Network {
                    context: format!("下载文件 ({active_url})"),
                    detail: format!("下载体积超出安全上限 ({received_total} B)，已中止"),
                });
            }

            self.bandwidth.record_bytes(len);
            if let Err(stall_reason) =
                stall_guard.observe_network_chunk(net_dt, len, &self.bandwidth)
            {
                if !is_on_community_edge {
                    self.gates.record_transient_failure(pool);
                }
                return Err(AppError::Network {
                    context: format!("下载文件 ({active_url})"),
                    detail: stall_reason,
                });
            }

            if let Some(h) = sha1_hasher.as_mut() {
                h.update(&chunk);
            }
            if let Some(h) = sha256_hasher.as_mut() {
                h.update(&chunk);
            }
            if let Some(h) = sha512_hasher.as_mut() {
                h.update(&chunk);
            }

            if let Some(buf) = in_mem.as_mut() {
                buf.extend_from_slice(&chunk);
            } else if let Some((path, writer, _)) = tmp_file_handle.as_mut() {
                writer
                    .write_all(&chunk)
                    .map_err(|e| AppError::io(format!("写入临时文件 {}", path.display()), e))?;
            }

            if let Some(acc) = accumulator.as_mut() {
                acc.add(len);
            }
        }

        if let Some(exp_size) = req.expected_size
            && received_total != exp_size
        {
            if !is_on_community_edge {
                self.gates.record_transient_failure(pool);
            }
            return Err(AppError::Network {
                context: format!("校验文件体积 ({active_url})"),
                detail: format!("文件字节长度不匹配 (期望 {exp_size}，实收 {received_total})"),
            });
        }

        match effective_hash {
            Some(ExpectedHash::Sha1(expected)) => {
                let actual = hex::encode(sha1_hasher.expect("sha1 initialized").finalize());
                if !actual.eq_ignore_ascii_case(expected) {
                    if !is_on_community_edge {
                        self.gates.record_transient_failure(pool);
                    }
                    return Err(AppError::Network {
                        context: format!("校验 SHA-1 ({active_url})"),
                        detail: format!("SHA-1 不匹配 (期望 {expected}，实算 {actual})"),
                    });
                }
            }
            Some(ExpectedHash::Sha256(expected)) => {
                let actual = hex::encode(sha256_hasher.expect("sha256 initialized").finalize());
                if !actual.eq_ignore_ascii_case(expected) {
                    if !is_on_community_edge {
                        self.gates.record_transient_failure(pool);
                    }
                    return Err(AppError::Network {
                        context: format!("校验 SHA-256 ({active_url})"),
                        detail: format!("SHA-256 不匹配 (期望 {expected}，实算 {actual})"),
                    });
                }
            }
            Some(ExpectedHash::Sha512(expected)) => {
                let actual = hex::encode(sha512_hasher.expect("sha512 initialized").finalize());
                if !actual.eq_ignore_ascii_case(expected) {
                    if !is_on_community_edge {
                        self.gates.record_transient_failure(pool);
                    }
                    return Err(AppError::Network {
                        context: format!("校验 SHA-512 ({active_url})"),
                        detail: format!("SHA-512 不匹配 (期望 {expected}，实算 {actual})"),
                    });
                }
            }
            None => {}
        }

        if let Some(buf) = in_mem {
            atomic_write_bytes_async(req.destination.clone(), buf).await?;
        } else if let Some((tmp_path, writer, guard)) = tmp_file_handle {
            let sync_path = tmp_path.clone();
            let mut guard = tokio::task::spawn_blocking(move || -> AppResult<TempFileGuard> {
                let file = writer.into_inner().map_err(|e| {
                    AppError::io(
                        format!("刷新缓冲区 {}", sync_path.display()),
                        e.into_error(),
                    )
                })?;
                file.sync_all().map_err(|e| {
                    AppError::io(format!("刷盘临时文件 {}", sync_path.display()), e)
                })?;
                drop(file);
                Ok(guard)
            })
            .await
            .map_err(|e| AppError::Internal(format!("等待临时文件刷盘任务失败: {e}")))??;

            atomic_rename_with_backoff_async(&tmp_path, &req.destination).await?;
            guard.disarm();
        }

        if let Some(acc) = accumulator.as_mut() {
            acc.finish();
        }
        Ok(())
    }
}
