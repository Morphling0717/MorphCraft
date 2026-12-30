use std::fs;
use std::path::{Path, PathBuf};

use core_storage::strip_disabled_suffix;
use core_types::{AppError, AppResult};

#[cfg(windows)]
fn is_reparse_point(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_meta: &fs::Metadata) -> bool {
    false
}

/// Strict sandbox fence for `DisableSuspectMods` & `NormalizeNonAsciiModFilenames`:
/// requires a single-segment `mods/<name>.jar` (or `.litemod`) path, blocks `..`/absolute/`:`/control chars,
/// and refuses symlinks or Windows NTFS reparse points on `mods/` and the target file.
pub fn validate_single_mod_rel_path(
    game_dir: &Path,
    raw_rel: &str,
) -> AppResult<(String, PathBuf)> {
    let clean = raw_rel.trim().replace('\\', "/");
    if clean.is_empty()
        || clean.starts_with('/')
        || clean.contains("..")
        || clean.contains(':')
        || clean.chars().any(char::is_control)
    {
        return Err(AppError::InvalidPath {
            path: raw_rel.to_string(),
            reason: "安全拦截：Mod 路径包含非法字符或越界段".to_string(),
        });
    }
    let Some(file_part) = clean.strip_prefix("mods/") else {
        return Err(AppError::InvalidPath {
            path: raw_rel.to_string(),
            reason: "安全拦截：仅允许操作 mods/ 目录下的单层 Mod 文件".to_string(),
        });
    };
    if file_part.is_empty() || file_part.contains('/') || file_part == "." || file_part == ".." {
        return Err(AppError::InvalidPath {
            path: raw_rel.to_string(),
            reason: "安全拦截：仅允许操作 mods/ 根目录下的单个 Mod 文件".to_string(),
        });
    }
    let (stripped, _) = strip_disabled_suffix(file_part);
    let lower_ext = stripped.to_ascii_lowercase();
    if !(lower_ext.ends_with(".jar") || lower_ext.ends_with(".litemod")) {
        return Err(AppError::InvalidPath {
            path: raw_rel.to_string(),
            reason: "安全拦截：仅允许操作 .jar 或 .litemod Mod 文件".to_string(),
        });
    }

    let mods_dir = game_dir.join("mods");
    let mods_meta = fs::symlink_metadata(&mods_dir)
        .map_err(|e| AppError::io(format!("检查 mods 目录 {}", mods_dir.display()), e))?;
    if !mods_meta.is_dir() || mods_meta.file_type().is_symlink() || is_reparse_point(&mods_meta) {
        return Err(AppError::InvalidPath {
            path: mods_dir.display().to_string(),
            reason: "安全拦截：mods 目录为符号链接或无效目录".to_string(),
        });
    }
    let canon_mods = dunce::canonicalize(&mods_dir)
        .map_err(|e| AppError::io(format!("规范化 mods 目录 {}", mods_dir.display()), e))?;
    let target = canon_mods.join(file_part);
    if let Ok(meta) = fs::symlink_metadata(&target)
        && (meta.file_type().is_symlink() || is_reparse_point(&meta))
    {
        return Err(AppError::InvalidPath {
            path: raw_rel.to_string(),
            reason: "安全拦截：目标 Mod 文件为符号链接或重解析点".to_string(),
        });
    }
    if target.parent() != Some(canon_mods.as_path()) {
        return Err(AppError::InvalidPath {
            path: raw_rel.to_string(),
            reason: "安全拦截：目标路径越界于 mods 目录之外".to_string(),
        });
    }
    Ok((clean, target))
}
