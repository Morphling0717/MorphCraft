use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use core_storage::{ContentDomain, unlink_cas_entry};
use core_types::{AppError, AppResult};
use sha2::{Digest as _, Sha256};
use zip::read::ZipFile;

/// Decodes a ZIP entry's raw filename bytes into UTF-8, falling back to `GB18030` (superset of GBK)
/// BEFORE any `\` -> `/` separator normalization so Chinese double-byte characters ending in `0x5C`
/// (e.g. `乗` `0x81 0x5C`, `俓` `0x82 0x5C`) are never split into bogus subdirectories.
pub fn decode_zip_entry_name<R: Read>(entry: &ZipFile<'_, R>) -> String {
    let raw = entry.name_raw();
    if let Ok(utf8) = std::str::from_utf8(raw) {
        return utf8.to_string();
    }
    let (decoded, _) = encoding_rs::GB18030.decode_without_bom_handling(raw);
    decoded.into_owned()
}

pub const MAX_SINGLE_OVERRIDE_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_TOTAL_ARCHIVE_EXTRACT_BYTES: u64 = 8 * 1024 * 1024 * 1024;
pub const MAX_MANIFEST_JSON_BYTES: u64 = 32 * 1024 * 1024;

/// All 30 Windows reserved device names (including COM0/LPT0 and superscript COM¹⁻³ / LPT¹⁻³).
const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "COM0",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM\u{00B9}",
    "COM\u{00B2}",
    "COM\u{00B3}",
    "LPT0",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT\u{00B9}",
    "LPT\u{00B2}",
    "LPT\u{00B3}",
];

/// Validates and normalizes an untrusted relative archive path against all 5 security layers:
/// 1. Rejects empty, absolute, UNC, drive letters, NTFS Alternate Data Streams (`:`), and control chars;
/// 2. Rejects `..`, `.`, and backslashes embedded inside segments (after standardizing ZIP separators);
/// 3. Rejects trailing spaces or trailing dots on any path segment (Windows path canonicalization bypass);
/// 4. Rejects all 28 Windows reserved device names (case-insensitive, before first `.`).
pub fn sanitize_archive_rel_path(raw: &str) -> AppResult<String> {
    if raw.is_empty() {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: "归档路径为空".to_string(),
        });
    }
    if raw.starts_with('/') || raw.starts_with('\\') || raw.starts_with("//") {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: "禁止绝对路径或 UNC 路径".to_string(),
        });
    }
    if raw.contains('\0') || raw.chars().any(|c| (c as u32) < 0x20) {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: "路径包含非法控制字符".to_string(),
        });
    }
    if raw.contains(':') {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: "禁止盘符前缀或 NTFS 备用数据流 (:)".to_string(),
        });
    }

    // Standard ZIP tools on Windows occasionally emit `\`, but we strictly reject `\\` or segment-level escapes
    let normalized = raw.replace('\\', "/");
    let mut clean_segments = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() {
            continue;
        }
        if seg == "." || seg == ".." {
            return Err(AppError::InvalidPath {
                path: raw.to_string(),
                reason: "检测到路径穿越成分 (.. / .)".to_string(),
            });
        }
        if seg.ends_with(' ') || seg.ends_with('.') {
            return Err(AppError::InvalidPath {
                path: raw.to_string(),
                reason: format!("路径段 '{seg}' 含 Windows 危险尾部空格或句点"),
            });
        }
        let stem = seg.split('.').next().unwrap_or(seg);
        let stem_upper = stem.to_uppercase();
        if WINDOWS_RESERVED_NAMES.contains(&stem_upper.as_str()) {
            return Err(AppError::InvalidPath {
                path: raw.to_string(),
                reason: format!("路径段 '{seg}' 命中 Windows 保留设备名"),
            });
        }
        clean_segments.push(seg);
    }

    if clean_segments.is_empty() {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: "规范化后归档路径为空".to_string(),
        });
    }

    Ok(clean_segments.join("/"))
}

/// Checks whether a ZIP entry represents a POSIX symlink (`S_IFLNK` or zip crate symlink helper).
pub fn is_zip_entry_symlink<R: Read>(entry: &ZipFile<'_, R>) -> bool {
    if entry.is_symlink() {
        return true;
    }
    if let Some(mode) = entry.unix_mode()
        && (mode & 0o170000) == 0o120000
    {
        return true;
    }
    false
}

/// Layer 5: Walks every existing ancestor directory between `root` and `target` on disk,
/// rejecting any symlink or Windows NTFS Reparse Point / Junction trampoline.
pub fn verify_no_symlink_or_reparse_in_ancestors(root: &Path, target: &Path) -> AppResult<()> {
    let rel = target
        .strip_prefix(root)
        .map_err(|_| AppError::InvalidPath {
            path: target.display().to_string(),
            reason: "目标路径越界于实例根目录之外".to_string(),
        })?;

    let mut cur = root.to_path_buf();
    for comp in rel.components() {
        cur.push(comp);
        if let Ok(meta) = fs::symlink_metadata(&cur)
            && (meta.file_type().is_symlink() || is_reparse_point(&meta))
        {
            return Err(AppError::InvalidPath {
                path: cur.display().to_string(),
                reason: "检测到符号链接或 NTFS 重解析点，已阻断越界写入".to_string(),
            });
        }
    }
    Ok(())
}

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

/// Reads a bounded ZIP entry into memory, enforcing a hard upper byte limit against Zip Bombs.
pub fn read_zip_entry_bounded<R: Read>(
    entry: &mut ZipFile<'_, R>,
    max_bytes: u64,
) -> AppResult<Vec<u8>> {
    let mut buf = Vec::new();
    let mut limited = entry.take(max_bytes.saturating_add(1));
    limited
        .read_to_end(&mut buf)
        .map_err(|e| AppError::io("读取整合包归档条目", e))?;
    if buf.len() as u64 > max_bytes {
        return Err(AppError::Validation(format!(
            "归档单文件解压体积超过安全上限 ({max_bytes} B)，疑似 Zip Bomb"
        )));
    }
    Ok(buf)
}

/// Computes SHA-256 and uncompressed byte length of a ZIP entry stream without touching disk,
/// enforcing `MAX_SINGLE_OVERRIDE_BYTES`.
pub fn hash_zip_entry_sha256<R: Read>(entry: &mut ZipFile<'_, R>) -> AppResult<(String, u64)> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    let mut limited = entry.take(MAX_SINGLE_OVERRIDE_BYTES.saturating_add(1));
    loop {
        let n = limited
            .read(&mut buf)
            .map_err(|e| AppError::io("流式校验整合包条目", e))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > MAX_SINGLE_OVERRIDE_BYTES {
            return Err(AppError::Validation(
                "整合包单文件解压超过 512 MiB 上限，已中止".to_string(),
            ));
        }
        hasher.update(&buf[..n]);
    }
    Ok((hex::encode(hasher.finalize()), total))
}

/// Extracts a ZIP entry directly to `dst` while computing its SHA-256 and enforcing both
/// per-file (`512 MiB`) and whole-archive (`8 GiB`) Zip Bomb quotas.
pub fn extract_zip_entry_to_file_bounded<R: Read>(
    entry: &mut ZipFile<'_, R>,
    root: &Path,
    dst: &Path,
    total_extracted: &mut u64,
) -> AppResult<(String, u64)> {
    verify_no_symlink_or_reparse_in_ancestors(root, dst)?;
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| AppError::io(format!("创建覆写父目录 {}", parent.display()), e))?;
        verify_no_symlink_or_reparse_in_ancestors(root, parent)?;
    }

    let tmp_dst = dst.with_file_name(format!(
        ".{}.{}.extract.tmp",
        dst.file_name().and_then(|n| n.to_str()).unwrap_or("ovr"),
        uuid::Uuid::now_v7().simple()
    ));
    struct Cleanup(Option<std::path::PathBuf>);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_file(p);
            }
        }
    }
    let mut guard = Cleanup(Some(tmp_dst.clone()));

    let mut out = File::create(&tmp_dst)
        .map_err(|e| AppError::io(format!("创建覆写临时文件 {}", tmp_dst.display()), e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut single_bytes = 0u64;

    loop {
        let n = entry
            .read(&mut buf)
            .map_err(|e| AppError::io("解压整合包条目", e))?;
        if n == 0 {
            break;
        }
        single_bytes = single_bytes.saturating_add(n as u64);
        *total_extracted = total_extracted.saturating_add(n as u64);
        if single_bytes > MAX_SINGLE_OVERRIDE_BYTES {
            return Err(AppError::Validation(
                "整合包单文件解压体积超出 512 MiB 安全上限，疑似 Zip Bomb".to_string(),
            ));
        }
        if *total_extracted > MAX_TOTAL_ARCHIVE_EXTRACT_BYTES {
            return Err(AppError::Validation(
                "整合包整包解压累计体积超出 8 GiB 安全上限，已中止".to_string(),
            ));
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|e| AppError::io(format!("写入覆写文件 {}", tmp_dst.display()), e))?;
    }
    out.flush()
        .map_err(|e| AppError::io(format!("刷新覆写文件 {}", tmp_dst.display()), e))?;
    drop(out);

    if fs::symlink_metadata(dst).is_ok() {
        unlink_cas_entry(dst, None)?;
    }
    atomic_rename_override(&tmp_dst, dst)?;
    guard.0 = None;

    Ok((hex::encode(hasher.finalize()), single_bytes))
}

pub(crate) fn atomic_rename_override(tmp_src: &Path, dst: &Path) -> AppResult<()> {
    let mut last_err = None;
    for attempt in 0..5u32 {
        match fs::rename(tmp_src, dst) {
            Ok(()) => return Ok(()),
            Err(err) => {
                last_err = Some(err);
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(20u64 * (1u64 << attempt)));
                }
            }
        }
    }
    Err(AppError::io(
        format!("原子落盘覆写文件 {}", dst.display()),
        last_err.unwrap_or_else(|| std::io::Error::other("rename failed")),
    ))
}

/// Computes SHA-256 of an existing local file on disk.
pub fn compute_disk_file_sha256(path: &Path) -> AppResult<(String, u64)> {
    let mut file = File::open(path)
        .map_err(|e| AppError::io(format!("读取本地配置 {}", path.display()), e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| AppError::io(format!("读取本地配置 {}", path.display()), e))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        hasher.update(&buf[..n]);
    }
    Ok((hex::encode(hasher.finalize()), total))
}

/// Physical hard-exclusion guard during in-place modpack updates:
/// NEVER deletes or overwrites player saves, screenshots, schematics, replays, or minimap data!
pub fn is_protected_user_save_path(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let first = lower.split('/').next().unwrap_or_default();
    if matches!(
        first,
        "saves"
            | "screenshots"
            | "journeymap"
            | "xaero"
            | "xaerowaypoints"
            | "xaeroworldmap"
            | "voxelmap"
            | "backups"
            | "logs"
            | "crash-reports"
            | "schematics"
            | "replay_recordings"
    ) {
        return true;
    }
    first.starts_with("xaerowaypoints_backup")
        || lower.starts_with("mods/mamiyaotaru/voxelmap")
        || lower.starts_with("mods/voxelmods/")
        || lower == "mods/voxelmods"
}

/// Identifies personal client preference files where player local edits win on true 3-way conflict
/// (writing the new modpack file alongside as `<file>.pack-new` instead of overwriting player bindings).
pub fn is_user_preference_override(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "options.txt"
            | "optionsof.txt"
            | "optionsshaders.txt"
            | "servers.dat"
            | "servers.dat_old"
            | "hotbar.nbt"
    )
}

/// Determines whether a bundled override file belongs to a CAS-managed archive domain
/// (`mods/`, `resourcepacks/`, `shaderpacks/`). Shader `.zip.txt` configs stay normal overrides!
pub fn classify_cas_domain_for_override(rel_path: &str) -> Option<ContentDomain> {
    let norm = rel_path.replace('\\', "/");
    let (dir, rest) = norm.split_once('/')?;
    // Only top-level archives directly inside the domain folder go through CAS
    if rest.contains('/') {
        return None;
    }
    let lower = rest.to_ascii_lowercase();
    let stripped = lower.strip_suffix(".disabled").unwrap_or(&lower);
    match dir.to_ascii_lowercase().as_str() {
        "mods"
            if stripped.ends_with(".jar")
                || stripped.ends_with(".zip")
                || stripped.ends_with(".litemod") =>
        {
            Some(ContentDomain::Mods)
        }
        "resourcepacks" if stripped.ends_with(".zip") => Some(ContentDomain::ResourcePacks),
        "shaderpacks" if stripped.ends_with(".zip") => Some(ContentDomain::ShaderPacks),
        _ => None,
    }
}
