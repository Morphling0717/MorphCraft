use std::path::Path;

use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SafetySeverity {
    /// Hard-blocking hazard: launcher should strongly urge immediate relocation before game install.
    Blocking,
    /// High-risk warning: user may proceed, but migrating `custom_data_dir` is strongly recommended.
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SafetyIssueCode {
    ArchiveTempExecution,
    ExclamationMarkInPhysicalPath,
    CloudSyncDirectory,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentSafetyIssue {
    pub code: SafetyIssueCode,
    pub severity: SafetySeverity,
    pub title: String,
    pub description: String,
    pub affected_path: String,
    pub recommended_action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentSafetyReport {
    pub safe_to_proceed: bool,
    pub issues: Vec<EnvironmentSafetyIssue>,
}

/// Pre-DB environmental safety guard (§4.1 & Stage 5-C / Gate 1.4).
///
/// Explicitly catches three catastrophic Chinese-desktop hazards:
/// 1. Running directly inside WinRAR / 7-Zip / Bandizip / Windows Explorer `%TEMP%` preview folders
///    (closing the archive tool wipes all saves!).
/// 2. Physical path containing `!` — modern Forge `ModLauncher` / `SecureJarHandler` invokes Java
///    `Path.toRealPath()` (bypassing NTFS Junctions!) and crashes `jar:file:/...!/` URL parsing.
/// 3. OneDrive / cloud sync folders (`IO_REPARSE_TAG_CLOUD` on Windows or known cloud directory paths)
///    causing random world corruption and file-lock crashes.
pub struct EnvironmentSafetyGuard;

impl EnvironmentSafetyGuard {
    pub fn inspect(exe_dir: &Path, physical_data_dir: &Path) -> EnvironmentSafetyReport {
        let mut issues = Vec::new();

        if is_unextracted_archive_temp_path(exe_dir) {
            issues.push(EnvironmentSafetyIssue {
                code: SafetyIssueCode::ArchiveTempExecution,
                severity: SafetySeverity::Blocking,
                title: "正在压缩包内直接运行".to_string(),
                description: "关闭压缩软件后，临时目录中的游戏文件和存档可能会被清空。".to_string(),
                affected_path: exe_dir.display().to_string(),
                recommended_action: "请先解压到普通文件夹（如 D:\\Games\\MorphCraft）后再运行。"
                    .to_string(),
            });
        }

        if contains_exclamation_mark(physical_data_dir) {
            issues.push(EnvironmentSafetyIssue {
                code: SafetyIssueCode::ExclamationMarkInPhysicalPath,
                severity: SafetySeverity::Blocking,
                title: "目录路径包含感叹号 `!`".to_string(),
                description: "路径中的 `!` 会导致 Java 和模组加载失败。".to_string(),
                affected_path: physical_data_dir.display().to_string(),
                recommended_action: "请将启动器移至不含 `!` 的文件夹。".to_string(),
            });
        }

        if is_cloud_sync_path(physical_data_dir) {
            issues.push(EnvironmentSafetyIssue {
                code: SafetyIssueCode::CloudSyncDirectory,
                severity: SafetySeverity::Warning,
                title: "数据目录位于网盘同步文件夹内".to_string(),
                description: "OneDrive 或网盘同步可能占用存档文件，导致坏档或闪退。".to_string(),
                affected_path: physical_data_dir.display().to_string(),
                recommended_action: "建议将启动器移至非同步本地目录（如 D:\\MorphCraft）。"
                    .to_string(),
            });
        }

        let safe_to_proceed = !issues
            .iter()
            .any(|i| i.severity == SafetySeverity::Blocking);

        EnvironmentSafetyReport {
            safe_to_proceed,
            issues,
        }
    }
}

/// Checks whether a path resides in an unextracted archive preview folder or macOS AppTranslocation.
pub fn is_unextracted_archive_temp_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    let lower = raw.to_ascii_lowercase();

    // macOS Gatekeeper AppTranslocation
    if lower.contains("/apptranslocation/") {
        return true;
    }

    let norm_path = lower.replace('/', "\\");
    let sys_temp = std::env::temp_dir()
        .to_string_lossy()
        .to_ascii_lowercase()
        .replace('/', "\\");
    let sys_temp_trim = sys_temp.trim_end_matches('\\');
    let canon_temp = dunce::canonicalize(std::env::temp_dir()).ok().map(|p| {
        p.to_string_lossy()
            .to_ascii_lowercase()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_string()
    });

    let in_temp = norm_path.contains("\\appdata\\local\\temp\\")
        || norm_path.contains("\\local settings\\temp\\")
        || (!sys_temp_trim.is_empty()
            && norm_path
                .strip_prefix(sys_temp_trim)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('\\')))
        || canon_temp.as_deref().is_some_and(|ct| {
            !ct.is_empty()
                && norm_path
                    .strip_prefix(ct)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
        });

    // Check individual path segments for well-known archive-tool temporary extraction prefixes
    for component in path.components() {
        let seg = component.as_os_str().to_string_lossy();
        let seg_lower = seg.to_ascii_lowercase();
        if seg_lower.starts_with("rar$ex")
            || seg_lower.starts_with("rar$di")
            || seg_lower.starts_with("rar$dr")
            || (in_temp && seg_lower.starts_with("7zo"))
            || (in_temp && seg_lower.starts_with("7ze"))
            || (in_temp && seg_lower.starts_with("bnz."))
            || (in_temp && is_explorer_temp_zip_segment(&seg_lower))
            || (in_temp && seg_lower.starts_with("wzse"))
            || (in_temp && seg_lower.starts_with("360zip$"))
            || (in_temp && seg_lower.starts_with("haozip"))
        {
            return true;
        }
    }

    false
}

fn is_explorer_temp_zip_segment(seg_lower: &str) -> bool {
    let Some(rest) = seg_lower.strip_prefix("temp") else {
        return false;
    };
    let Some((digits, tail)) = rest.split_once('_') else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && tail.contains(".zip")
}

/// Detects ASCII `!` in a physical path (fatal to JVM `jar:file:/...!/` and Forge `SecureJarHandler`).
pub fn contains_exclamation_mark(path: &Path) -> bool {
    path.to_string_lossy().contains('!')
}

/// Detects OneDrive / cloud-sync directories via both Windows NTFS cloud reparse tags
/// (`FILE_ATTRIBUTE_REPARSE_POINT` + `IO_REPARSE_TAG_CLOUD` `0x9000_0000..=0x9000_FFFF`
/// or `FILE_ATTRIBUTE_RECALL_ON_*`) and path heuristics across all platforms.
pub fn is_cloud_sync_path(path: &Path) -> bool {
    if has_cloud_path_segment(path) {
        return true;
    }

    #[cfg(target_os = "windows")]
    {
        if has_windows_cloud_reparse_ancestor(path) {
            return true;
        }
    }

    false
}

fn has_cloud_path_segment(path: &Path) -> bool {
    for component in path.components() {
        let seg = component.as_os_str().to_string_lossy().to_ascii_lowercase();
        if seg == "onedrive"
            || seg.starts_with("onedrive - ")
            || seg == "onedriveconsumer"
            || seg == "icloud drive"
            || seg == "com~apple~clouddocs"
            || seg == "baidunetdisk"
            || seg == "baidusyncdisk"
        {
            return true;
        }
    }
    false
}

#[cfg(target_os = "windows")]
fn has_windows_cloud_reparse_ancestor(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FindClose, FindFirstFileW, WIN32_FIND_DATAW,
    };

    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    const IO_REPARSE_TAG_CLOUD_MASK: u32 = 0xFFFF_0000;
    const IO_REPARSE_TAG_CLOUD_PREFIX: u32 = 0x9000_0000;

    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() || ancestor.parent().is_none() {
            break;
        }
        let Ok(meta) = std::fs::symlink_metadata(ancestor) else {
            continue;
        };
        let attrs = meta.file_attributes();
        if (attrs & (FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)) != 0 {
            return true;
        }
        if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            let clean_ancestor = ancestor.components().as_path();
            let wide: Vec<u16> = clean_ancestor
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut find_data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
            let handle = unsafe { FindFirstFileW(wide.as_ptr(), &mut find_data) };
            if handle != INVALID_HANDLE_VALUE {
                unsafe {
                    FindClose(handle);
                }
                let tag = find_data.dwReserved0;
                if (tag & IO_REPARSE_TAG_CLOUD_MASK) == IO_REPARSE_TAG_CLOUD_PREFIX {
                    return true;
                }
            }
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn detects_archive_temp_exclamation_and_onedrive_hazards() {
        let winrar_exe =
            PathBuf::from(r"C:\Users\Player\AppData\Local\Temp\Rar$EXa1234.5678\MorphCraft");
        let bang_data = PathBuf::from(r"D:\Games\My!Pack\launcher_data");
        let report = EnvironmentSafetyGuard::inspect(&winrar_exe, &bang_data);
        assert!(!report.safe_to_proceed);
        assert!(
            report
                .issues
                .iter()
                .any(|i| i.code == SafetyIssueCode::ArchiveTempExecution)
        );
        assert!(
            report
                .issues
                .iter()
                .any(|i| i.code == SafetyIssueCode::ExclamationMarkInPhysicalPath)
        );

        let clean_exe = PathBuf::from(r"D:\Games\MorphCraft");
        let onedrive_data =
            PathBuf::from(r"C:\Users\Player\OneDrive\Desktop\MorphCraft\launcher_data");
        let od_report = EnvironmentSafetyGuard::inspect(&clean_exe, &onedrive_data);
        assert!(od_report.safe_to_proceed);
        assert_eq!(od_report.issues.len(), 1);
        assert_eq!(
            od_report.issues[0].code,
            SafetyIssueCode::CloudSyncDirectory
        );

        let safe_data = PathBuf::from(r"D:\Games\MorphCraft\launcher_data");
        let ok_report = EnvironmentSafetyGuard::inspect(&clean_exe, &safe_data);
        assert!(ok_report.safe_to_proceed);
        assert!(ok_report.issues.is_empty());

        // Regression: `D:\7zone\MorphCraft` outside `%TEMP%` must NOT false-positive as 7-Zip temp!
        let seven_zone = PathBuf::from(r"D:\7zone\MorphCraft");
        assert!(!is_unextracted_archive_temp_path(&seven_zone));
        let real_7z_temp = PathBuf::from(r"C:\Users\Player\AppData\Local\Temp\7zO1234.tmp");
        assert!(is_unextracted_archive_temp_path(&real_7z_temp));
        let explorer_temp2 =
            PathBuf::from(r"C:\Users\Player\AppData\Local\Temp\Temp2_MorphCraft.zip\MorphCraft");
        assert!(is_unextracted_archive_temp_path(&explorer_temp2));
    }
}
