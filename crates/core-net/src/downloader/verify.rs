use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use bytes::BytesMut;
use core_types::{AppError, AppResult};
use futures_util::StreamExt;
use sha1::{Digest as _, Sha1};
use sha2::{Sha256, Sha512};
use uuid::Uuid;

use super::stream_commit::TempFileGuard;
use super::types::ExpectedHash;

pub(super) fn is_valid_sha1_hex(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn verify_file_matches(path: &Path, expected: Option<&ExpectedHash>) -> AppResult<bool> {
    match expected {
        Some(ExpectedHash::Sha1(h)) => verify_file_sha1(path, h),
        Some(ExpectedHash::Sha256(h)) => verify_file_sha256(path, h),
        Some(ExpectedHash::Sha512(h)) => verify_file_sha512(path, h),
        None => Ok(fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false)),
    }
}

pub fn verify_file_sha1(path: &Path, expected_hex: &str) -> AppResult<bool> {
    let mut file = File::open(path)
        .map_err(|e| AppError::io(format!("打开校验文件 {}", path.display()), e))?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| AppError::io(format!("读取校验文件 {}", path.display()), e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    Ok(actual.eq_ignore_ascii_case(expected_hex))
}

pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> AppResult<bool> {
    let mut file = File::open(path)
        .map_err(|e| AppError::io(format!("打开校验文件 {}", path.display()), e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| AppError::io(format!("读取校验文件 {}", path.display()), e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    Ok(actual.eq_ignore_ascii_case(expected_hex))
}

pub fn verify_file_sha512(path: &Path, expected_hex: &str) -> AppResult<bool> {
    let mut file = File::open(path)
        .map_err(|e| AppError::io(format!("打开校验文件 {}", path.display()), e))?;
    let mut hasher = Sha512::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| AppError::io(format!("读取校验文件 {}", path.display()), e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    Ok(actual.eq_ignore_ascii_case(expected_hex))
}

pub async fn read_bounded_bytes(
    resp: reqwest::Response,
    max_bytes: usize,
    timeout: Duration,
    context_url: &str,
) -> AppResult<Vec<u8>> {
    if let Some(cl) = resp.content_length()
        && cl > max_bytes as u64
    {
        return Err(AppError::Network {
            context: format!("读取响应 ({context_url})"),
            detail: format!("响应体积超出上限 ({cl} > {max_bytes} B)"),
        });
    }

    tokio::time::timeout(timeout, async move {
        let mut out = Vec::with_capacity(
            resp.content_length()
                .map(|c| (c as usize).min(max_bytes))
                .unwrap_or(8 * 1024),
        );
        let mut stream = resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res.map_err(|e| AppError::Network {
                context: format!("读取响应流 ({context_url})"),
                detail: e.to_string(),
            })?;
            if out.len().saturating_add(chunk.len()) > max_bytes {
                return Err(AppError::Network {
                    context: format!("读取响应流 ({context_url})"),
                    detail: format!("响应体积超出安全上限 ({max_bytes} B)"),
                });
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    })
    .await
    .map_err(|_| AppError::Network {
        context: format!("读取响应 ({context_url})"),
        detail: format!("读取超时 ({}s)", timeout.as_secs()),
    })?
}

pub(super) async fn verify_file_matches_async(
    path: &Path,
    expected: Option<&ExpectedHash>,
) -> AppResult<bool> {
    let path = path.to_path_buf();
    let expected = expected.cloned();
    tokio::task::spawn_blocking(move || verify_file_matches(&path, expected.as_ref()))
        .await
        .map_err(|e| AppError::Internal(format!("等待文件校验任务失败: {e}")))?
}

pub(super) async fn verify_file_sha1_async(path: &Path, expected_hex: &str) -> AppResult<bool> {
    let path = path.to_path_buf();
    let expected_hex = expected_hex.to_string();
    tokio::task::spawn_blocking(move || verify_file_sha1(&path, &expected_hex))
        .await
        .map_err(|e| AppError::Internal(format!("等待 SHA-1 校验任务失败: {e}")))?
}

pub(super) async fn atomic_write_bytes_async(target: PathBuf, data: BytesMut) -> AppResult<()> {
    let target_for_blocking = target.clone();
    let (tmp_path, mut guard) =
        tokio::task::spawn_blocking(move || -> AppResult<(PathBuf, TempFileGuard)> {
            let parent = target_for_blocking
                .parent()
                .ok_or_else(|| AppError::InvalidPath {
                    path: target_for_blocking.display().to_string(),
                    reason: "缺少父目录".to_string(),
                })?;
            fs::create_dir_all(parent)
                .map_err(|e| AppError::io(format!("创建目录 {}", parent.display()), e))?;

            let tmp = parent.join(format!(
                ".{}.{}.tmp",
                target_for_blocking
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("bin"),
                Uuid::now_v7()
            ));
            let guard = TempFileGuard::new(tmp.clone());
            {
                let mut f = File::create(&tmp)
                    .map_err(|e| AppError::io(format!("创建临时文件 {}", tmp.display()), e))?;
                f.write_all(&data)
                    .map_err(|e| AppError::io(format!("写入临时文件 {}", tmp.display()), e))?;
                f.sync_all()
                    .map_err(|e| AppError::io(format!("刷盘临时文件 {}", tmp.display()), e))?;
            }
            Ok((tmp, guard))
        })
        .await
        .map_err(|e| AppError::Internal(format!("等待落盘写入任务失败: {e}")))??;

    atomic_rename_with_backoff_async(&tmp_path, &target).await?;
    guard.disarm();
    Ok(())
}

pub(super) async fn atomic_rename_with_backoff_async(src: &Path, dst: &Path) -> AppResult<()> {
    let mut last_err = None;
    for attempt in 0..5u32 {
        match fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(err) => {
                last_err = Some(err);
                tokio::time::sleep(Duration::from_millis(20u64 * (1u64 << attempt))).await;
            }
        }
    }
    let _ = fs::remove_file(src);
    Err(AppError::io(
        format!("原子落盘 {}", dst.display()),
        last_err.unwrap_or_else(|| std::io::Error::other("rename failed")),
    ))
}
