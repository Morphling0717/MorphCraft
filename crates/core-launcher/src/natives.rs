use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use core_java::safe_join_under;
use core_types::{AppError, AppResult};
use tracing::debug;

/// Extracts native library JARs into a per-launch isolated directory (`<instance_dir>/natives-<launch_id>/`),
/// honoring `extract.exclude`, defending against Zip Slip, and renaming `.jnilib` -> `.dylib` on macOS.
pub fn extract_natives_isolated(
    instance_root: &Path,
    launch_id: &str,
    native_jars: &[(PathBuf, Vec<String>)],
) -> AppResult<PathBuf> {
    let natives_dir = instance_root.join(format!("natives-{launch_id}"));
    fs::create_dir_all(&natives_dir)
        .map_err(|e| AppError::io(format!("创建 Natives 目录 {}", natives_dir.display()), e))?;

    for (jar_path, excludes) in native_jars {
        if !jar_path.is_file() {
            continue;
        }
        let file = File::open(jar_path)
            .map_err(|e| AppError::io(format!("打开 Native JAR {}", jar_path.display()), e))?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| {
            AppError::Internal(format!(
                "解析 Native JAR 失败 ({}): {e}",
                jar_path.display()
            ))
        })?;

        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| AppError::Internal(format!("读取 Native JAR 条目失败: {e}")))?;
            let raw_name = entry.name().to_string();
            if entry.is_dir() || is_excluded(&raw_name, excludes) {
                continue;
            }

            // macOS Java 8+ requires `.dylib` instead of legacy `.jnilib` (Stage 3-A)
            #[cfg(target_os = "macos")]
            let target_rel = if let Some(stem) = raw_name.strip_suffix(".jnilib") {
                format!("{stem}.dylib")
            } else {
                raw_name.clone()
            };
            #[cfg(not(target_os = "macos"))]
            let target_rel = raw_name;

            let out_path = safe_join_under(&natives_dir, &target_rel)?;
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| AppError::io("创建 Native 子目录", e))?;
            }
            let mut out = File::create(&out_path)
                .map_err(|e| AppError::io(format!("写出 Native 文件 {}", out_path.display()), e))?;
            io::copy(&mut entry, &mut out)
                .map_err(|e| AppError::io(format!("流式解压 Native {}", out_path.display()), e))?;
        }
    }

    debug!(dir = %natives_dir.display(), jars = native_jars.len(), "Extracted isolated natives");
    Ok(natives_dir)
}

fn is_excluded(entry_name: &str, excludes: &[String]) -> bool {
    let norm = entry_name.replace('\\', "/");
    if norm.starts_with("META-INF/") || norm == "META-INF" {
        return true;
    }
    excludes.iter().any(|ex| {
        let ex_norm = ex.replace('\\', "/");
        norm.starts_with(&ex_norm)
    })
}

/// Best-effort cleanup of stale `natives-*` folders (skips any folder locked by another running game).
pub fn cleanup_stale_natives_dirs(instance_root: &Path, keep_dir: Option<&Path>) {
    let Ok(entries) = fs::read_dir(instance_root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if Some(path.as_path()) == keep_dir {
            continue;
        }
        if path.is_dir()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("natives-"))
        {
            let _ = fs::remove_dir_all(&path);
        }
    }
}
