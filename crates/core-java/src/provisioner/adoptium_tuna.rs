use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use core_net::{
    CandidateUrl, DownloadRequest, MirrorPreference, NetClient, TUNA_ADOPTIUM_MIRROR, UpstreamPool,
};
use core_types::{AppError, AppResult, TaskNode};
use serde::Deserialize;
use tracing::{info, warn};
use uuid::Uuid;

use crate::scanner::{JavaArch, JavaRuntimeInfo};

pub use super::adoptium_parser::{
    build_adoptium_asset_download_request, build_tuna_download_request,
    parse_latest_tuna_adoptium_archive, parse_sha256_checksum_file,
};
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

#[allow(clippy::too_many_arguments)]
async fn try_provision_from_tuna(
    net: &NetClient,
    tuna_root: &str,
    required_major: u32,
    arch: &str,
    os: &str,
    archive_ext: &str,
    archive_path: &Path,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<()> {
    if tuna_root.is_empty() {
        return Err(AppError::Network {
            context: format!("从清华 TUNA 获取 Java {required_major} 运行时"),
            detail: "未配置清华 TUNA 镜像源地址".to_string(),
        });
    }

    let mut last_err: Option<AppError> = None;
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
            archive_path.to_path_buf(),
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
            Ok(_) => return Ok(()),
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

    Err(last_err.unwrap_or_else(|| AppError::Network {
        context: format!("从清华 TUNA 获取 Java {required_major} 运行时"),
        detail: "未能在清华 TUNA 镜像中找到带合法 SHA-256 校验值的运行时归档".to_string(),
    }))
}

async fn try_provision_from_official_adoptium(
    net: &NetClient,
    api_root: &str,
    required_major: u32,
    arch: &str,
    os: &str,
    archive_path: &Path,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<()> {
    let mut last_err: Option<AppError> = None;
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
                        archive_path.to_path_buf(),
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
    let req = chosen_req.ok_or_else(|| {
        last_err.unwrap_or_else(|| AppError::Network {
            context: format!("获取 Adoptium Java {required_major} 校验摘要"),
            detail:
                "安全拦截：未能从镜像或官方 API 获取带合法 SHA-256 校验值的运行时归档，已拒绝无校验下载"
                    .to_string(),
        })
    })?;

    let progress = task_node.map(|n| (n.as_ref(), None));
    net.download_file(&req, progress).await?;
    Ok(())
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

    match net.mirror_preference() {
        MirrorPreference::SmartDomestic => {
            match try_provision_from_tuna(
                net,
                tuna_root,
                required_major,
                arch,
                os,
                archive_ext,
                &archive_path,
                task_node,
            )
            .await
            {
                Ok(()) => {}
                Err(AppError::Canceled) => return Err(AppError::Canceled),
                Err(tuna_err) => {
                    warn!(
                        major = required_major,
                        error = %tuna_err,
                        "TUNA Java provisioning failed under SmartDomestic; falling back to Official Adoptium v3"
                    );
                    try_provision_from_official_adoptium(
                        net,
                        api_root,
                        required_major,
                        arch,
                        os,
                        &archive_path,
                        task_node,
                    )
                    .await?;
                }
            }
        }
        MirrorPreference::OfficialFirst => {
            match try_provision_from_official_adoptium(
                net,
                api_root,
                required_major,
                arch,
                os,
                &archive_path,
                task_node,
            )
            .await
            {
                Ok(()) => {}
                Err(AppError::Canceled) => return Err(AppError::Canceled),
                Err(off_err) => {
                    warn!(
                        major = required_major,
                        error = %off_err,
                        "Official Adoptium v3 provisioning failed under OfficialFirst; falling back to Tsinghua TUNA"
                    );
                    try_provision_from_tuna(
                        net,
                        tuna_root,
                        required_major,
                        arch,
                        os,
                        archive_ext,
                        &archive_path,
                        task_node,
                    )
                    .await?;
                }
            }
        }
        MirrorPreference::OfficialOnly => {
            try_provision_from_official_adoptium(
                net,
                api_root,
                required_major,
                arch,
                os,
                &archive_path,
                task_node,
            )
            .await?;
        }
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
