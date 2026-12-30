use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use core_net::{
    CandidateUrl, DownloadRequest, ExpectedHash, MirrorPreference, NetClient, TUNA_ADOPTIUM_MIRROR,
    UpstreamPool,
};
use core_types::{AppError, AppResult, TaskNode};
use serde::Deserialize;
use tracing::{info, warn};
use uuid::Uuid;

use crate::scanner::{JavaArch, JavaRuntimeInfo};

use super::archive::{extract_tar_gz_safe_cancellable, extract_zip_safe_cancellable};
use super::{
    StagingDirGuard, check_not_canceled, finalize_and_verify_staged_runtime, run_cancellable,
};

const ADOPTIUM_API_BASE: &str = "https://api.adoptium.net";

#[derive(Debug, Deserialize)]
struct AdoptiumAssetItem {
    binary: AdoptiumBinaryInfo,
}

#[derive(Debug, Deserialize)]
struct AdoptiumBinaryInfo {
    package: AdoptiumPackageInfo,
}

#[derive(Debug, Deserialize)]
struct AdoptiumPackageInfo {
    checksum: String,
    link: String,
    size: u64,
}

/// Validates and extracts a lowercase 64-character hexadecimal SHA-256 digest from `.sha256.txt`
/// sidecar content or an API checksum field.
pub fn parse_sha256_checksum_file(raw: &str) -> Option<String> {
    let token = raw.split_whitespace().next()?.trim();
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(token.to_ascii_lowercase())
    } else {
        None
    }
}

/// Constructs a verified Tsinghua TUNA JRE/JDK download request, refusing any archive lacking
/// a valid 64-hex SHA-256 checksum.
pub fn build_tuna_download_request(
    tuna_archive_url: String,
    raw_sha256_txt: Option<&str>,
    destination: PathBuf,
) -> AppResult<DownloadRequest> {
    let sha256_hex = raw_sha256_txt
        .and_then(parse_sha256_checksum_file)
        .ok_or_else(|| AppError::Network {
            context: format!("校验清华 TUNA Java 归档摘要 ({tuna_archive_url})"),
            detail: "安全拦截：未能获取合法的 64 位 SHA-256 校验值，已拒绝下载未校验运行时"
                .to_string(),
        })?;

    Ok(DownloadRequest {
        candidates: vec![CandidateUrl {
            url: tuna_archive_url,
            pool: UpstreamPool::JavaMirror,
        }],
        destination,
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex)),
        expected_size: None,
        is_long_tail: false,
    })
}

/// Constructs a verified Adoptium v3 asset download request, refusing any asset lacking a valid
/// 64-hex SHA-256 checksum.
pub fn build_adoptium_asset_download_request(
    package_link: &str,
    package_checksum: &str,
    package_size: u64,
    direct_fallback_url: &str,
    mirror_pref: MirrorPreference,
    destination: PathBuf,
) -> AppResult<DownloadRequest> {
    let trimmed_link = package_link.trim();
    if trimmed_link.is_empty() {
        return Err(AppError::Network {
            context: "解析 Adoptium v3 运行时下载地址".to_string(),
            detail: "安全拦截：Adoptium 元数据缺少有效的归档下载链接".to_string(),
        });
    }
    let sha256_hex =
        parse_sha256_checksum_file(package_checksum).ok_or_else(|| AppError::Network {
            context: format!("校验 Adoptium v3 运行时摘要 ({trimmed_link})"),
            detail: "安全拦截：Adoptium 元数据缺少合法的 64 位 SHA-256 校验值，已拒绝无校验下载"
                .to_string(),
        })?;

    let mut req = DownloadRequest::from_official(
        trimmed_link,
        mirror_pref,
        destination,
        Some(ExpectedHash::Sha256(sha256_hex)),
        (package_size > 0).then_some(package_size),
    );
    if !direct_fallback_url.trim().is_empty() {
        req.candidates.push(CandidateUrl {
            url: direct_fallback_url.to_string(),
            pool: UpstreamPool::JavaMirror,
        });
    }
    Ok(req)
}

pub async fn provision_from_adoptium(
    net: &NetClient,
    managed_runtimes_dir: &Path,
    required_major: u32,
    host_arch: JavaArch,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<JavaRuntimeInfo> {
    provision_from_adoptium_with_endpoints(
        net,
        managed_runtimes_dir,
        required_major,
        host_arch,
        task_node,
        TUNA_ADOPTIUM_MIRROR,
        ADOPTIUM_API_BASE,
    )
    .await
}

pub async fn provision_from_adoptium_with_endpoints(
    net: &NetClient,
    managed_runtimes_dir: &Path,
    required_major: u32,
    host_arch: JavaArch,
    task_node: Option<&Arc<TaskNode>>,
    tuna_mirror_base: &str,
    adoptium_api_base: &str,
) -> AppResult<JavaRuntimeInfo> {
    check_not_canceled(task_node).await?;

    let os = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };
    let arch = match host_arch {
        JavaArch::Aarch64 if !(cfg!(target_os = "windows") && required_major < 17) => "aarch64",
        JavaArch::X86 => "x32",
        _ => "x64",
    };

    let archive_ext = if cfg!(target_os = "windows") {
        "zip"
    } else {
        "tar.gz"
    };
    fs::create_dir_all(managed_runtimes_dir)
        .map_err(|e| AppError::io("创建托管运行时根目录", e))?;

    let staging_dir = managed_runtimes_dir.join(format!(
        ".staging-temurin-{required_major}-{arch}-{}",
        Uuid::now_v7()
    ));
    fs::create_dir_all(&staging_dir).map_err(|e| AppError::io("创建 Adoptium 暂存目录", e))?;
    let staging_guard = StagingDirGuard::new(staging_dir.clone());

    let archive_path = staging_dir.join(format!("temurin-{required_major}-{arch}.{archive_ext}"));
    let extract_dir = managed_runtimes_dir.join(format!("temurin-{required_major}-{arch}"));

    if let Some(node) = task_node {
        node.set_message(format!(
            "正在从清华 TUNA / Adoptium 下载现代便携 Java {required_major} 运行时..."
        ));
    }

    let tuna_root = tuna_mirror_base.trim_end_matches('/');
    let api_root = adoptium_api_base.trim_end_matches('/');
    let mut last_err: Option<AppError> = None;
    let mut downloaded_from_tuna = false;

    if net.mirror_preference() == MirrorPreference::SmartDomestic && !tuna_root.is_empty() {
        for image_type in ["jre", "jdk"] {
            check_not_canceled(task_node).await?;
            let dir_url = format!("{tuna_root}/{required_major}/{image_type}/{arch}/{os}/");
            let cands = [CandidateUrl {
                url: dir_url.clone(),
                pool: UpstreamPool::JavaMirror,
            }];
            let html = match run_cancellable(
                task_node,
                net.fetch_text_from_candidates(&cands, Duration::from_secs(10)),
            )
            .await
            {
                Ok(text) => text,
                Err(AppError::Canceled) => return Err(AppError::Canceled),
                Err(err) => {
                    last_err = Some(err);
                    continue;
                }
            };

            let Some(filename) = parse_latest_tuna_adoptium_archive(&html, archive_ext) else {
                continue;
            };

            let tuna_archive_url = format!("{dir_url}{filename}");
            let sha_url = format!("{tuna_archive_url}.sha256.txt");
            let sha_cands = [CandidateUrl {
                url: sha_url,
                pool: UpstreamPool::JavaMirror,
            }];
            let sha_txt = match run_cancellable(
                task_node,
                net.fetch_text_from_candidates(&sha_cands, Duration::from_secs(6)),
            )
            .await
            {
                Ok(txt) => Some(txt),
                Err(AppError::Canceled) => return Err(AppError::Canceled),
                Err(err) => {
                    warn!(
                        major = required_major,
                        image_type,
                        url = %tuna_archive_url,
                        error = %err,
                        "Failed to fetch TUNA .sha256.txt sidecar; refusing unverified archive download"
                    );
                    None
                }
            };

            let tuna_req = match build_tuna_download_request(
                tuna_archive_url.clone(),
                sha_txt.as_deref(),
                archive_path.clone(),
            ) {
                Ok(req) => req,
                Err(err) => {
                    warn!(
                        major = required_major,
                        image_type,
                        url = %tuna_archive_url,
                        error = %err,
                        "TUNA Adoptium archive missing valid SHA-256; skipping candidate"
                    );
                    last_err = Some(err);
                    continue;
                }
            };

            info!(
                major = required_major,
                image_type,
                url = %tuna_archive_url,
                "Discovered verified portable Adoptium runtime from Tsinghua TUNA"
            );
            let progress = task_node.map(|n| (n.as_ref(), None));
            match net.download_file(&tuna_req, progress).await {
                Ok(_) => {
                    downloaded_from_tuna = true;
                    break;
                }
                Err(AppError::Canceled) => return Err(AppError::Canceled),
                Err(err) => {
                    warn!(
                        major = required_major,
                        image_type,
                        error = %err,
                        "TUNA archive download failed; trying next verified source"
                    );
                    last_err = Some(err);
                }
            }
        }
    }

    if !downloaded_from_tuna {
        let mut chosen_req: Option<DownloadRequest> = None;
        for image_type in ["jre", "jdk"] {
            check_not_canceled(task_node).await?;
            let assets_api_url = format!(
                "{api_root}/v3/assets/latest/{required_major}/hotspot?architecture={arch}&image_type={image_type}&os={os}&vendor=eclipse"
            );
            let direct_fallback_url = format!(
                "{api_root}/v3/binary/latest/{required_major}/ga/{os}/{arch}/{image_type}/hotspot/normal/eclipse"
            );
            match run_cancellable(
                task_node,
                net.fetch_json::<Vec<AdoptiumAssetItem>>(&assets_api_url),
            )
            .await
            {
                Ok(items) => {
                    if let Some(first) = items.first() {
                        match build_adoptium_asset_download_request(
                            &first.binary.package.link,
                            &first.binary.package.checksum,
                            first.binary.package.size,
                            &direct_fallback_url,
                            net.mirror_preference(),
                            archive_path.clone(),
                        ) {
                            Ok(req) => {
                                chosen_req = Some(req);
                                break;
                            }
                            Err(err) => {
                                warn!(
                                    major = required_major,
                                    image_type,
                                    error = %err,
                                    "Adoptium v3 asset lacked valid 64-hex SHA-256; refusing asset"
                                );
                                last_err = Some(err);
                            }
                        }
                    }
                }
                Err(AppError::Canceled) => return Err(AppError::Canceled),
                Err(err) => {
                    last_err = Some(err);
                }
            }
        }

        // Security invariant: NEVER fall back to an unhashed `/v3/binary/latest/...` download
        // with `expected_hash: None`.
        let req = match chosen_req {
            Some(r) => r,
            None => {
                return Err(last_err.unwrap_or_else(|| AppError::Network {
                    context: format!("获取 Adoptium Java {required_major} 校验摘要"),
                    detail:
                        "安全拦截：未能从镜像或官方 API 获取带合法 SHA-256 校验值的运行时归档，已拒绝无校验下载"
                            .to_string(),
                }));
            }
        };

        let progress = task_node.map(|n| (n.as_ref(), None));
        net.download_file(&req, progress).await?;
    }

    check_not_canceled(task_node).await?;
    if let Some(node) = task_node {
        node.set_message(format!("正在解压便携 Java {required_major} 运行时..."));
    }

    let archive_clone = archive_path.clone();
    let staging_clone = staging_dir.clone();
    let node_clone = task_node.cloned();
    tokio::task::spawn_blocking(move || -> AppResult<()> {
        if cfg!(target_os = "windows") {
            extract_zip_safe_cancellable(&archive_clone, &staging_clone, node_clone.as_deref())?;
        } else {
            extract_tar_gz_safe_cancellable(&archive_clone, &staging_clone, node_clone.as_deref())?;
        }
        let _ = fs::remove_file(&archive_clone);
        Ok(())
    })
    .await
    .map_err(|e| AppError::Internal(format!("解压线程异常: {e}")))??;

    finalize_and_verify_staged_runtime(
        staging_dir,
        extract_dir,
        staging_guard,
        host_arch,
        required_major,
        "Adoptium",
        task_node,
    )
    .await
}

/// Parses Tsinghua TUNA's `/Adoptium/{major}/{jre|jdk}/{arch}/{os}/` HTML directory listing
/// and returns the highest-version portable archive filename matching `archive_ext` (`zip` or `tar.gz`).
pub fn parse_latest_tuna_adoptium_archive(html: &str, archive_ext: &str) -> Option<String> {
    let suffix = format!(".{archive_ext}");
    let mut candidates: Vec<String> = Vec::new();
    let mut rest = html;

    while let Some(pos) = rest.find("href=\"") {
        rest = &rest[pos + 6..];
        let Some(end) = rest.find('"') else {
            break;
        };
        let raw_href = rest[..end].trim();
        rest = &rest[end + 1..];

        let cleaned = raw_href.strip_prefix("./").unwrap_or(raw_href);
        if cleaned.is_empty()
            || cleaned.contains('/')
            || cleaned.contains('\\')
            || cleaned.contains("..")
            || cleaned.contains('?')
            || cleaned.contains('#')
        {
            continue;
        }
        let lower = cleaned.to_ascii_lowercase();
        if !lower.starts_with("openjdk") || !lower.ends_with(&suffix) {
            continue;
        }
        if lower.contains("debugimage")
            || lower.contains("testimage")
            || lower.contains("static-libs")
            || lower.contains("sources")
        {
            continue;
        }
        candidates.push(cleaned.to_string());
    }

    candidates.sort_by(|a, b| compare_natural_filename(a, b));
    candidates.pop()
}

fn compare_natural_filename(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = a.as_bytes().iter().peekable();
    let mut ib = b.as_bytes().iter().peekable();
    while let (Some(&ca), Some(&cb)) = (ia.peek(), ib.peek()) {
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let mut na: u64 = 0;
            while let Some(&d) = ia.peek()
                && d.is_ascii_digit()
            {
                na = na.saturating_mul(10).saturating_add((d - b'0') as u64);
                ia.next();
            }
            let mut nb: u64 = 0;
            while let Some(&d) = ib.peek()
                && d.is_ascii_digit()
            {
                nb = nb.saturating_mul(10).saturating_add((d - b'0') as u64);
                ib.next();
            }
            match na.cmp(&nb) {
                std::cmp::Ordering::Equal => continue,
                ord => return ord,
            }
        } else {
            ia.next();
            ib.next();
            match ca.cmp(cb) {
                std::cmp::Ordering::Equal => continue,
                ord => return ord,
            }
        }
    }
    a.len().cmp(&b.len())
}
