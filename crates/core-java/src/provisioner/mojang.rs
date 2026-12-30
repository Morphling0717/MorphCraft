use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use core_net::{DownloadRequest, ExpectedHash, NetClient};
use core_types::{AppError, AppResult, TaskNode};
use futures_util::stream::{self, TryStreamExt};
use serde::Deserialize;
use uuid::Uuid;

use crate::scanner::{JavaArch, JavaRuntimeInfo};

use super::archive::validate_relative_link_target;
use super::selector::safe_join_under;
use super::{
    StagingDirGuard, check_not_canceled, finalize_and_verify_staged_runtime, run_cancellable,
};

/// Mojang official runtime index (automatically accelerated via BMCLAPI in `core-net`).
const MOJANG_JAVA_MANIFEST_URL: &str = "https://piston-meta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";

#[derive(Debug, Deserialize)]
struct MojangRuntimeEntry {
    manifest: MojangRuntimeManifestRef,
}

#[derive(Debug, Deserialize)]
struct MojangRuntimeManifestRef {
    sha1: String,
    size: u64,
    url: String,
}

#[derive(Debug, Deserialize)]
struct MojangRuntimeFileList {
    files: HashMap<String, MojangRuntimeNode>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum MojangRuntimeNode {
    Directory,
    File {
        downloads: MojangRuntimeDownloads,
        #[serde(default)]
        executable: bool,
    },
    Link {
        target: String,
    },
}

#[derive(Debug, Deserialize)]
struct MojangRuntimeDownloads {
    raw: MojangRuntimeManifestRef,
}

pub fn mojang_platform_key(host_arch: JavaArch, required_major: u32) -> Option<&'static str> {
    if cfg!(target_os = "windows") {
        Some(match host_arch {
            JavaArch::Aarch64 if required_major >= 17 => "windows-arm64",
            JavaArch::X86 => "windows-x86",
            _ => "windows-x64",
        })
    } else if cfg!(target_os = "macos") {
        Some(match host_arch {
            JavaArch::Aarch64 if required_major >= 17 => "mac-os-arm64",
            _ => "mac-os",
        })
    } else {
        match host_arch {
            // Mojang does not distribute Linux ARM64 runtimes; use Adoptium/TUNA instead
            JavaArch::Aarch64 => None,
            JavaArch::X86 => Some("linux-i386"),
            JavaArch::X86_64 => Some("linux"),
        }
    }
}

pub fn mojang_component_candidates(required_major: u32) -> &'static [&'static str] {
    match required_major {
        8 => &["jre-legacy"],
        16 => &["java-runtime-alpha", "java-runtime-gamma"],
        17 => &["java-runtime-gamma", "java-runtime-beta"],
        21 => &["java-runtime-delta"],
        25 => &["java-runtime-epsilon"],
        // Non-Mojang majors (e.g. Java 11, 22, 23, 24) MUST route straight to Adoptium/TUNA!
        _ => &[],
    }
}

pub async fn provision_from_mojang_manifest(
    net: &NetClient,
    managed_runtimes_dir: &Path,
    required_major: u32,
    host_arch: JavaArch,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<JavaRuntimeInfo> {
    check_not_canceled(task_node).await?;

    let platform_key = mojang_platform_key(host_arch, required_major).ok_or_else(|| {
        AppError::Internal(format!(
            "Mojang 官方运行库不提供当前架构 ({host_arch:?}) 的原生包"
        ))
    })?;

    let all: HashMap<String, HashMap<String, Vec<MojangRuntimeEntry>>> =
        run_cancellable(task_node, net.fetch_json(MOJANG_JAVA_MANIFEST_URL)).await?;

    let platform_map = all
        .get(platform_key)
        .ok_or_else(|| AppError::Internal(format!("Mojang 运行时索引未包含平台 {platform_key}")))?;

    let (component_name, entry) = mojang_component_candidates(required_major)
        .iter()
        .find_map(|&comp| {
            platform_map
                .get(comp)
                .and_then(|list| list.first())
                .map(|e| (comp, e))
        })
        .ok_or_else(|| {
            AppError::Internal(format!(
                "Mojang 运行时索引未找到 Java {required_major} ({platform_key})"
            ))
        })?;

    fs::create_dir_all(managed_runtimes_dir)
        .map_err(|e| AppError::io("创建托管运行时根目录", e))?;

    let target_root = managed_runtimes_dir.join(format!("mojang-{component_name}-{platform_key}"));
    let staging_root = managed_runtimes_dir.join(format!(
        ".staging-mojang-{required_major}-{}",
        Uuid::now_v7()
    ));
    fs::create_dir_all(&staging_root).map_err(|e| {
        AppError::io(
            format!("创建托管 Java 暂存目录 {}", staging_root.display()),
            e,
        )
    })?;
    let staging_guard = StagingDirGuard::new(staging_root.clone());

    // Download manifest with strict SHA-1 verification before trusting its file list
    let manifest_path = staging_root.join(".mojang-manifest.json");
    let manifest_req = DownloadRequest::from_official(
        &entry.manifest.url,
        net.mirror_preference(),
        manifest_path.clone(),
        Some(ExpectedHash::Sha1(entry.manifest.sha1.clone())),
        Some(entry.manifest.size),
    );
    let manifest_progress = task_node.map(|n| (n.as_ref(), None));
    net.download_file(&manifest_req, manifest_progress).await?;
    check_not_canceled(task_node).await?;

    let manifest_raw = fs::read_to_string(&manifest_path)
        .map_err(|e| AppError::io("读取 Mojang 运行时清单", e))?;
    let _ = fs::remove_file(&manifest_path);
    let file_list: MojangRuntimeFileList = serde_json::from_str(&manifest_raw)
        .map_err(|e| AppError::Internal(format!("解析 Mojang 运行时清单 JSON 失败: {e}")))?;

    let mut downloads = Vec::new();
    let mut executable_files = Vec::new();
    let mut symlinks = Vec::new();

    for (rel_path, node) in file_list.files {
        let safe_dst = safe_join_under(&staging_root, &rel_path)?;
        match node {
            MojangRuntimeNode::Directory => {
                fs::create_dir_all(&safe_dst)
                    .map_err(|e| AppError::io(format!("创建目录 {}", safe_dst.display()), e))?;
            }
            MojangRuntimeNode::File {
                downloads: dl,
                executable,
            } => {
                if executable {
                    executable_files.push(safe_dst.clone());
                }
                downloads.push(DownloadRequest::from_official(
                    &dl.raw.url,
                    net.mirror_preference(),
                    safe_dst,
                    Some(ExpectedHash::Sha1(dl.raw.sha1)),
                    Some(dl.raw.size),
                ));
            }
            MojangRuntimeNode::Link { target } => {
                let parent = safe_dst.parent().unwrap_or(&staging_root);
                validate_relative_link_target(&staging_root, parent, &target)?;
                symlinks.push((safe_dst, target));
            }
        }
    }

    let total_files = downloads.len();
    if let Some(node) = task_node {
        node.set_message(format!(
            "正在下载便携 Java {required_major}（共 {total_files} 个组件文件）..."
        ));
    }

    let net_cloned = net.clone();
    let node_cloned = task_node.cloned();
    stream::iter(downloads.into_iter().enumerate().map(Ok))
        .try_for_each_concurrent(16, move |(idx, mut req)| {
            let net_ref = net_cloned.clone();
            let node_ref = node_cloned.clone();
            if total_files.saturating_sub(idx) <= 8 {
                req.is_long_tail = true;
            }
            async move {
                check_not_canceled(node_ref.as_ref()).await?;
                let progress = node_ref.as_deref().map(|n| (n, None));
                net_ref.download_file(&req, progress).await.map(|_| ())
            }
        })
        .await?;

    check_not_canceled(task_node).await?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in executable_files {
            if let Ok(meta) = fs::metadata(&path) {
                let mut perms = meta.permissions();
                perms.set_mode(0o755);
                let _ = fs::set_permissions(&path, perms);
            }
        }
        for (link_path, target) in symlinks {
            if !link_path.exists() {
                if let Some(parent) = link_path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = std::os::unix::fs::symlink(target, &link_path);
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (executable_files, symlinks);
    }

    finalize_and_verify_staged_runtime(
        staging_root,
        target_root,
        staging_guard,
        host_arch,
        required_major,
        "Mojang",
        task_node,
    )
    .await
}
