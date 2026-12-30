use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};

use core_types::{AppError, AppResult, TaskNode};

use super::selector::safe_join_under;

/// Hard upper bound for extracted JDK/JRE archives (1.5 GiB) to block decompression bombs.
const MAX_JAVA_EXTRACT_BYTES: u64 = 1_536 * 1024 * 1024;

pub fn extract_zip_safe(archive_path: &Path, dst_root: &Path) -> AppResult<()> {
    extract_zip_safe_cancellable(archive_path, dst_root, None)
}

pub fn extract_zip_safe_cancellable(
    archive_path: &Path,
    dst_root: &Path,
    task_node: Option<&TaskNode>,
) -> AppResult<()> {
    use std::io::Read as _;
    let file = File::open(archive_path).map_err(|e| AppError::io("打开 Java ZIP 压缩包", e))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| AppError::Internal(format!("解析 Java ZIP 失败: {e}")))?;

    let mut extracted_total = 0u64;
    for i in 0..archive.len() {
        if task_node.is_some_and(TaskNode::is_canceled) {
            return Err(AppError::Canceled);
        }
        let mut entry = archive
            .by_index(i)
            .map_err(|e| AppError::Internal(format!("读取 ZIP 条目失败: {e}")))?;
        if entry
            .unix_mode()
            .is_some_and(|mode| (mode & 0o170_000) == 0o120_000)
        {
            return Err(AppError::InvalidPath {
                path: entry.name().to_string(),
                reason: "Java ZIP 压缩包不允许包含符号链接".to_string(),
            });
        }
        let out_path = safe_join_under(dst_root, entry.name())?;
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| AppError::io("创建解压子目录", e))?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| AppError::io("创建解压父目录", e))?;
            }
            let mut out_file =
                File::create(&out_path).map_err(|e| AppError::io("创建解压文件", e))?;
            let remaining = MAX_JAVA_EXTRACT_BYTES.saturating_sub(extracted_total);
            let written = io::copy(
                &mut (&mut entry).take(remaining.saturating_add(1)),
                &mut out_file,
            )
            .map_err(|e| AppError::io("流式写入解压文件", e))?;
            extracted_total = extracted_total.saturating_add(written);
            if extracted_total > MAX_JAVA_EXTRACT_BYTES {
                return Err(AppError::Validation(
                    "安全拦截：Java 压缩包解压体积超过 1.5 GiB 上限".to_string(),
                ));
            }
        }
    }
    Ok(())
}

/// Validates that a symlink target relative to `link_parent` lexically resolves inside `root`
/// (blocking Tar-Slip / symlink escape attacks such as `../../etc/passwd` or `/etc/passwd`).
pub(crate) fn validate_relative_link_target(
    root: &Path,
    link_parent: &Path,
    target: &str,
) -> AppResult<PathBuf> {
    let normalized = target.replace('\\', "/");
    let target_path = Path::new(&normalized);
    if target_path.is_absolute() || normalized.starts_with('/') {
        return Err(AppError::InvalidPath {
            path: target.to_string(),
            reason: "检测到符号链接绝对路径越界，已拦截".to_string(),
        });
    }

    let rel_parent = link_parent
        .strip_prefix(root)
        .map_err(|_| AppError::InvalidPath {
            path: link_parent.display().to_string(),
            reason: "符号链接父目录不在安全根目录内".to_string(),
        })?;

    let mut stack: Vec<std::ffi::OsString> = rel_parent
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_os_string()),
            _ => None,
        })
        .collect();

    for comp in target_path.components() {
        match comp {
            Component::Normal(seg) => stack.push(seg.to_os_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                if stack.pop().is_none() {
                    return Err(AppError::InvalidPath {
                        path: target.to_string(),
                        reason: "检测到符号链接 `..` 逃逸出解压根目录，已拦截".to_string(),
                    });
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::InvalidPath {
                    path: target.to_string(),
                    reason: "检测到符号链接非法根前缀，已拦截".to_string(),
                });
            }
        }
    }

    let mut resolved = root.to_path_buf();
    for seg in stack {
        resolved.push(seg);
    }
    Ok(resolved)
}

pub fn extract_tar_gz_safe(archive_path: &Path, dst_root: &Path) -> AppResult<()> {
    extract_tar_gz_safe_cancellable(archive_path, dst_root, None)
}

pub fn extract_tar_gz_safe_cancellable(
    archive_path: &Path,
    dst_root: &Path,
    task_node: Option<&TaskNode>,
) -> AppResult<()> {
    use std::io::Read as _;
    let file = File::open(archive_path).map_err(|e| AppError::io("打开 Java tar.gz 压缩包", e))?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    let mut deferred_hardlinks: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut deferred_symlinks: Vec<(PathBuf, String)> = Vec::new();
    let mut extracted_total = 0u64;

    for entry_res in archive
        .entries()
        .map_err(|e| AppError::Internal(format!("读取 tar.gz 条目失败: {e}")))?
    {
        if task_node.is_some_and(TaskNode::is_canceled) {
            return Err(AppError::Canceled);
        }
        let mut entry = entry_res.map_err(|e| AppError::io("读取 tar 条目", e))?;
        let entry_type = entry.header().entry_type();
        #[cfg(unix)]
        let entry_mode = entry.header().mode().ok();
        let path_cow = entry.path().map_err(|e| AppError::io("解析 tar 路径", e))?;
        let out_path = safe_join_under(dst_root, &path_cow.to_string_lossy())?;

        if entry_type.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| AppError::io("创建目录", e))?;
            #[cfg(unix)]
            if let Some(mode) = entry_mode {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(
                    &out_path,
                    fs::Permissions::from_mode((mode & 0o777) | 0o700),
                );
            }
        } else if entry_type.is_file() {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| AppError::io("创建父目录", e))?;
            }
            if out_path
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_symlink())
            {
                return Err(AppError::InvalidPath {
                    path: out_path.display().to_string(),
                    reason: "安全拦截：禁止覆盖符号链接目标文件".to_string(),
                });
            }
            let mut out_file = File::create(&out_path).map_err(|e| AppError::io("创建文件", e))?;
            let remaining = MAX_JAVA_EXTRACT_BYTES.saturating_sub(extracted_total);
            let written = io::copy(
                &mut (&mut entry).take(remaining.saturating_add(1)),
                &mut out_file,
            )
            .map_err(|e| AppError::io("写出文件", e))?;
            extracted_total = extracted_total.saturating_add(written);
            if extracted_total > MAX_JAVA_EXTRACT_BYTES {
                return Err(AppError::Validation(
                    "安全拦截：Java tar.gz 解压体积超过 1.5 GiB 上限".to_string(),
                ));
            }
            #[cfg(unix)]
            if let Some(mode) = entry_mode {
                use std::os::unix::fs::PermissionsExt;
                let safe_mode = (mode & 0o777) | 0o600;
                let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(safe_mode));
            }
        } else if entry_type.is_symlink() {
            let link_name = entry
                .link_name()
                .map_err(|e| AppError::io("读取 tar 符号链接目标", e))?
                .ok_or_else(|| AppError::InvalidPath {
                    path: out_path.display().to_string(),
                    reason: "tar 符号链接缺少目标路径".to_string(),
                })?;
            let link_str = link_name.to_string_lossy().to_string();
            let parent = out_path.parent().unwrap_or(dst_root);
            validate_relative_link_target(dst_root, parent, &link_str)?;
            // Defer ALL symlink creation until AFTER all regular files and directories are written
            // so chained-symlink Tar-Slip (`a/b -> ..` + `a/b/c/d/e/escape -> ../../../../../out`)
            // can NEVER redirect subsequent regular file writes outside `dst_root`!
            deferred_symlinks.push((out_path, link_str));
        } else if entry_type.is_hard_link() {
            let link_name = entry
                .link_name()
                .map_err(|e| AppError::io("读取 tar 硬链接目标", e))?
                .ok_or_else(|| AppError::InvalidPath {
                    path: out_path.display().to_string(),
                    reason: "tar 硬链接缺少目标路径".to_string(),
                })?;
            let target_path = safe_join_under(dst_root, &link_name.to_string_lossy())?;
            deferred_hardlinks.push((target_path, out_path));
        }
    }

    for (target, link_dst) in deferred_hardlinks {
        if task_node.is_some_and(TaskNode::is_canceled) {
            return Err(AppError::Canceled);
        }
        if let Some(p) = link_dst.parent() {
            fs::create_dir_all(p).map_err(|e| AppError::io("创建硬链接父目录", e))?;
        }
        if target.is_file() && fs::hard_link(&target, &link_dst).is_err() {
            fs::copy(&target, &link_dst).map_err(|e| AppError::io("回退复制 tar 硬链接", e))?;
        }
    }

    let canon_root =
        dunce::canonicalize(dst_root).map_err(|e| AppError::io("规范化解压根目录", e))?;
    for (link_dst, link_str) in deferred_symlinks {
        if task_node.is_some_and(TaskNode::is_canceled) {
            return Err(AppError::Canceled);
        }
        let parent = link_dst.parent().unwrap_or(dst_root);
        fs::create_dir_all(parent).map_err(|e| AppError::io("创建符号链接父目录", e))?;
        let canon_parent =
            dunce::canonicalize(parent).map_err(|e| AppError::io("规范化符号链接父目录", e))?;
        if !canon_parent.starts_with(&canon_root) {
            return Err(AppError::InvalidPath {
                path: link_dst.display().to_string(),
                reason: "安全拦截：检测到链式符号链接逃逸解压根目录".to_string(),
            });
        }
        validate_relative_link_target(&canon_root, &canon_parent, &link_str)?;
        if link_dst.symlink_metadata().is_ok() {
            return Err(AppError::InvalidPath {
                path: link_dst.display().to_string(),
                reason: "安全拦截：符号链接目标路径已被常规文件占用".to_string(),
            });
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&link_str, &link_dst)
                .map_err(|e| AppError::io("还原 tar 符号链接", e))?;
        }
    }
    Ok(())
}
