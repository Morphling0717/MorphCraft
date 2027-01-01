//! Five Zero-Trust Iron Gates for P2P room environment synchronization.
//!
//! Defends the Guest machine against malicious or compromised Hosts:
//! 1. Protocol-level absence of `vmOptions`, `mcOptions`, and shell hooks.
//! 2. Dual directory + case-insensitive extension allowlist, 29-extension executable denylist,
//!    root `.minecraft/` file freeze (protecting `options.txt` & `servers.dat`), saves protection,
//!    case-insensitive collision detection, and LSTAT / NTFS reparse-point symlink traversal block.
//! 3. Mandatory 64-char SHA-256 + 40-char SHA-1 hashes & strict single-file / total-room quotas.
//! 4. Zero remote URLs in manifests + explicit Guest confirmation for unverified custom `.jar` mods.
//! 5. Exclusive instance lock & pre-sync Time Machine backup snapshot.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use core_types::{AppError, AppResult};

pub const MAX_SINGLE_FILE_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB
pub const MAX_TOTAL_SYNC_BYTES: u64 = 8 * 1024 * 1024 * 1024; // 8 GiB
pub const MAX_MANIFEST_FILES: usize = 4_000;
const MAX_REL_PATH_LEN: usize = 260;

/// Global executable & native binary denylist (case-insensitive, always blocked everywhere).
const GLOBAL_FORBIDDEN_EXTENSIONS: &[&str] = &[
    "exe", "dll", "so", "dylib", "bat", "cmd", "ps1", "psm1", "psd1", "vbs", "vbe", "jse", "wsf",
    "wsh", "sh", "bash", "zsh", "msi", "msp", "scr", "com", "pif", "lnk", "reg", "py", "pyw",
    "class", "hta", "cpl",
];

/// Hard-protected player data & launcher directories (never readable or writable via P2P sync).
const PROTECTED_TOP_DIRS: &[&str] = &[
    "saves",
    "screenshots",
    "logs",
    "crash-reports",
    "journeymap",
    "xaero",
    "xaeroworldmap",
    "xaerominimap",
    "voxelmap",
    "schematics",
    "litematics",
    "backups",
    "natives",
    "libraries",
    "versions",
    "assets",
    "runtime",
];

/// Windows reserved device filenames (blocked regardless of extension or case).
const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPathDomain {
    CasMods,
    CasResourcePacks,
    CasShaderPacks,
    Config,
    KubeJs,
    Scripts,
    PatchouliBooks,
    Tacz,
}

impl SyncPathDomain {
    pub const fn is_cas(self) -> bool {
        matches!(
            self,
            Self::CasMods | Self::CasResourcePacks | Self::CasShaderPacks
        )
    }

    pub const fn cas_resource_type(self) -> &'static str {
        match self {
            Self::CasMods => "mod",
            Self::CasResourcePacks => "resourcepack",
            Self::CasShaderPacks => "shaderpack",
            _ => "config",
        }
    }
}

/// Validates a relative file path against Gate 2 and classifies its sync domain.
pub fn validate_p2p_sync_relative_path(raw: &str) -> AppResult<SyncPathDomain> {
    if raw.is_empty() || raw.len() > MAX_REL_PATH_LEN {
        return Err(AppError::Validation(format!("同步路径长度非法：{raw}")));
    }
    if raw.starts_with('/') || raw.ends_with('/') || raw.contains("//") {
        return Err(AppError::Validation(format!(
            "同步路径不能以斜杠开头/结尾或包含连续斜杠：{raw}"
        )));
    }
    if raw
        .bytes()
        .any(|b| b == 0 || b == b'\\' || b == b':' || b < 0x20 || b == 0x7F)
    {
        return Err(AppError::Validation(format!(
            "同步路径包含非法字符（反斜杠、冒号或控制字符）：{raw}"
        )));
    }

    let segments: Vec<&str> = raw.split('/').collect();
    // Gate 2 hard rule: NEVER allow writing directly into `.minecraft/` root (`options.txt`, `servers.dat`, etc.)
    if segments.len() < 2 {
        return Err(AppError::Validation(format!(
            "安全沙箱拦截：禁止同步修改 .minecraft 根目录文件（{raw}）。"
        )));
    }

    for &seg in &segments {
        if seg.is_empty() || seg == "." || seg == ".." || seg.ends_with(' ') || seg.ends_with('.') {
            return Err(AppError::Validation(format!(
                "安全沙箱拦截：检测到非法路径段或目录穿越（{raw}）。"
            )));
        }
        let stem = seg.split('.').next().unwrap_or(seg);
        if WINDOWS_RESERVED_NAMES
            .iter()
            .any(|res| stem.eq_ignore_ascii_case(res))
        {
            return Err(AppError::Validation(format!(
                "安全沙箱拦截：路径包含 Windows 保留设备名（{raw}）。"
            )));
        }
    }

    let top_lower = segments[0].to_ascii_lowercase();
    if PROTECTED_TOP_DIRS.contains(&top_lower.as_str()) {
        return Err(AppError::Validation(format!(
            "安全沙箱拦截：禁止同步受保护目录 '{top_lower}/'（{raw}）。"
        )));
    }

    let file_name = *segments.last().unwrap_or(&"");
    let ext_lower = Path::new(file_name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext_lower.is_empty() {
        return Err(AppError::Validation(format!(
            "安全沙箱拦截：拒绝无扩展名文件（{raw}）。"
        )));
    }

    if GLOBAL_FORBIDDEN_EXTENSIONS.contains(&ext_lower.as_str()) {
        return Err(AppError::Validation(format!(
            "安全沙箱拦截：禁止同步可执行/脚本文件 '.{ext_lower}'（{raw}）。"
        )));
    }

    let domain = match top_lower.as_str() {
        "mods" => {
            if segments.len() != 2 {
                return Err(AppError::Validation(format!(
                    "安全沙箱拦截：mods/ 不允许嵌套子目录同步（{raw}）。"
                )));
            }
            if !matches!(ext_lower.as_str(), "jar" | "litemod" | "zip") {
                return Err(AppError::Validation(format!(
                    "安全沙箱拦截：mods/ 仅允许 .jar/.litemod/.zip（{raw}）。"
                )));
            }
            SyncPathDomain::CasMods
        }
        "resourcepacks" => {
            if segments.len() != 2 || ext_lower != "zip" {
                return Err(AppError::Validation(format!(
                    "安全沙箱拦截：resourcepacks/ 仅允许顶层 .zip 资源包（{raw}）。"
                )));
            }
            SyncPathDomain::CasResourcePacks
        }
        "shaderpacks" => {
            if segments.len() != 2 || !matches!(ext_lower.as_str(), "zip" | "txt") {
                return Err(AppError::Validation(format!(
                    "安全沙箱拦截：shaderpacks/ 仅允许顶层 .zip 光影或 .txt 光影配置（{raw}）。"
                )));
            }
            if ext_lower == "zip" {
                SyncPathDomain::CasShaderPacks
            } else {
                SyncPathDomain::Config
            }
        }
        "config" | "defaultconfigs" => {
            if ext_lower == "jar" {
                return Err(AppError::Validation(format!(
                    "安全沙箱拦截：禁止在配置目录同步 .jar 文件（{raw}）。"
                )));
            }
            if !matches!(
                ext_lower.as_str(),
                "toml"
                    | "json"
                    | "json5"
                    | "cfg"
                    | "conf"
                    | "properties"
                    | "yaml"
                    | "yml"
                    | "txt"
                    | "ini"
                    | "snbt"
                    | "nbt"
                    | "dat"
                    | "csv"
                    | "xml"
                    | "zs"
                    | "kjs"
            ) {
                return Err(AppError::Validation(format!(
                    "安全沙箱拦截：配置目录不支持扩展名 '.{ext_lower}'（{raw}）。"
                )));
            }
            SyncPathDomain::Config
        }
        "kubejs" => {
            if let Some(second) = segments.get(1) {
                let sec_lower = second.to_ascii_lowercase();
                if matches!(sec_lower.as_str(), "cache" | "exported" | "probe") {
                    return Err(AppError::Validation(format!(
                        "安全沙箱拦截：跳过 KubeJS 缓存目录（{raw}）。"
                    )));
                }
            }
            if !matches!(
                ext_lower.as_str(),
                "js" | "ts"
                    | "json"
                    | "json5"
                    | "toml"
                    | "txt"
                    | "png"
                    | "ogg"
                    | "mcmeta"
                    | "lang"
                    | "properties"
                    | "cfg"
                    | "zs"
                    | "snbt"
                    | "nbt"
            ) {
                return Err(AppError::Validation(format!(
                    "安全沙箱拦截：kubejs/ 不支持扩展名 '.{ext_lower}'（{raw}）。"
                )));
            }
            SyncPathDomain::KubeJs
        }
        "scripts" => {
            if !matches!(
                ext_lower.as_str(),
                "zs" | "json" | "json5" | "txt" | "cfg" | "toml"
            ) {
                return Err(AppError::Validation(format!(
                    "安全沙箱拦截：scripts/ 不支持扩展名 '.{ext_lower}'（{raw}）。"
                )));
            }
            SyncPathDomain::Scripts
        }
        "patchouli_books" => {
            if !matches!(
                ext_lower.as_str(),
                "json" | "json5" | "txt" | "png" | "mcmeta" | "lang"
            ) {
                return Err(AppError::Validation(format!(
                    "安全沙箱拦截：patchouli_books/ 不支持扩展名 '.{ext_lower}'（{raw}）。"
                )));
            }
            SyncPathDomain::PatchouliBooks
        }
        "tacz" => {
            if !matches!(
                ext_lower.as_str(),
                "json"
                    | "json5"
                    | "toml"
                    | "txt"
                    | "png"
                    | "ogg"
                    | "mcmeta"
                    | "lang"
                    | "obj"
                    | "mtl"
                    | "bbmodel"
                    | "zip"
            ) {
                return Err(AppError::Validation(format!(
                    "安全沙箱拦截：tacz/ 不支持扩展名 '.{ext_lower}'（{raw}）。"
                )));
            }
            SyncPathDomain::Tacz
        }
        other => {
            return Err(AppError::Validation(format!(
                "安全沙箱拦截：不允许同步白名单以外的目录 '{other}/'（{raw}）。"
            )));
        }
    };

    Ok(domain)
}

/// Validates hex hash formatting (`expected_len` = 64 for SHA-256, 40 for SHA-1).
pub fn validate_hex_digest(label: &str, value: &str, expected_len: usize) -> AppResult<()> {
    if value.len() != expected_len || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::Validation(format!(
            "安全沙箱拦截：{label} 校验和格式无效（需 {expected_len} 位十六进制）。"
        )));
    }
    Ok(())
}

/// Rejects case-insensitive duplicate paths AND file-vs-directory prefix collisions across all entries.
pub fn assert_no_case_insensitive_or_prefix_collisions<'a>(
    relative_paths: impl IntoIterator<Item = &'a str>,
) -> AppResult<()> {
    let mut exact_lower = HashSet::new();
    let mut dir_prefixes_lower = HashSet::new();
    let mut all_lower = Vec::new();

    for raw in relative_paths {
        let lower = raw.to_ascii_lowercase();
        if !exact_lower.insert(lower.clone()) {
            return Err(AppError::Validation(format!(
                "安全沙箱拦截：检测到大小写碰撞路径（{raw}）。"
            )));
        }
        let mut cur = String::new();
        let parts: Vec<&str> = lower.split('/').collect();
        for seg in &parts[..parts.len().saturating_sub(1)] {
            if !cur.is_empty() {
                cur.push('/');
            }
            cur.push_str(seg);
            dir_prefixes_lower.insert(cur.clone());
        }
        all_lower.push((raw, lower));
    }

    for (raw, lower) in all_lower {
        if dir_prefixes_lower.contains(&lower) {
            return Err(AppError::Validation(format!(
                "安全沙箱拦截：文件路径与目录前缀冲突（{raw}）。"
            )));
        }
    }
    Ok(())
}

/// Walks every existing ancestor from `root_dir` down to `root_dir/<relative_path>` using
/// `symlink_metadata` (LSTAT) + Windows `FILE_ATTRIBUTE_REPARSE_POINT` to block symlink/junction escapes.
pub fn ensure_no_symlink_along_ancestors(root_dir: &Path, relative_path: &str) -> AppResult<()> {
    if is_symlink_or_reparse_point(root_dir)? {
        return Err(AppError::Validation(format!(
            "安全沙箱拦截：目标实例目录本身是符号链接/挂载点（{}）。",
            root_dir.display()
        )));
    }
    let mut cursor = root_dir.to_path_buf();
    for segment in relative_path.split('/') {
        cursor.push(segment);
        if is_symlink_or_reparse_point(&cursor)? {
            return Err(AppError::Validation(format!(
                "安全沙箱拦截：检测到符号链接或 NTFS Junction 路径跳板（{relative_path}）。"
            )));
        }
    }
    Ok(())
}

pub fn is_symlink_or_reparse_point(path: &Path) -> AppResult<bool> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            return Err(AppError::io(
                format!("检查路径符号链接 {}", path.display()),
                e,
            ));
        }
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        Ok(meta.file_type().is_symlink()
            || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0)
    }
    #[cfg(not(windows))]
    {
        Ok(meta.file_type().is_symlink())
    }
}
