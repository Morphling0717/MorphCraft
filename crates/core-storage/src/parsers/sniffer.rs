use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::parsers::mod_metadata::{DetectedResourceKind, parse_archive_metadata};
use crate::world_peeler::WorldArchivePeelPlan;

const ZIP_LOCAL_MAGIC: &[u8; 4] = b"PK\x03\x04";
const RAR_MAGIC: &[u8; 4] = b"Rar!";
const SEVEN_Z_MAGIC: &[u8; 6] = b"7z\xBC\xAF\x27\x1C";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DroppedPathAction {
    InstallMod,
    InstallResourcePack,
    InstallShaderPack,
    InstallWorldSave,
    ModpackHint,
    UnsupportedArchive,
    Ignored,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DroppedPathInspection {
    pub source_path: String,
    pub original_name: String,
    pub normalized_name: String,
    pub action: DroppedPathAction,
    pub display_title: String,
    pub detail: String,
    pub loader_hints: Vec<String>,
    pub mod_version: Option<String>,
    pub warning: Option<String>,
}

/// Strips a trailing `.disabled` suffix (case-insensitive, UTF-8 char-boundary safe for CJK names)
/// returning `(base_name, is_enabled)`.
pub fn strip_disabled_suffix(file_name: &str) -> (&str, bool) {
    let suffix = ".disabled";
    if file_name.len() > suffix.len() {
        let split_at = file_name.len() - suffix.len();
        if file_name.is_char_boundary(split_at)
            && file_name[split_at..].eq_ignore_ascii_case(suffix)
        {
            return (&file_name[..split_at], false);
        }
    }
    (file_name, true)
}

/// Normalizes malformed mobile QQ / browser mod suffixes (`.jar.zip`, `.jar.1`, `.apk`, `.zip`, `.JAR`)
/// into clean lowercase Minecraft-loadable `.jar` / `.litemod` filenames (compatible with case-sensitive Linux).
pub fn normalize_mod_filename(raw_name: &str, is_liteloader: bool) -> String {
    let (base, _) = strip_disabled_suffix(raw_name.trim());
    let mut stem = base;

    // Strip stacked malformed browser/QQ tails cleanly (case-insensitive, UTF-8 boundary safe)
    loop {
        let lower = stem.to_ascii_lowercase();
        let mut trimmed = None;
        for tail in [
            ".jar.zip",
            ".jar.1",
            ".jar.tmp",
            ".jar.apk",
            ".litemod.zip",
            ".apk",
            ".zip",
            ".jar",
            ".litemod",
        ] {
            if lower.ends_with(tail) {
                let cut = stem.len() - tail.len();
                if cut > 0 && stem.is_char_boundary(cut) {
                    trimmed = Some(&stem[..cut]);
                    break;
                }
            }
        }
        match trimmed {
            Some(next) => stem = next,
            None => break,
        }
    }

    let ext = if is_liteloader { ".litemod" } else { ".jar" };
    format!("{stem}{ext}")
}

/// Fast (`< 15ms`) 7-level magic & archive central-directory sniffer for any dropped file or folder.
pub fn inspect_dropped_path(path: &Path) -> DroppedPathInspection {
    let source_path = dunce::simplified(path).display().to_string();
    let original_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string();

    if path.is_dir() {
        if path.join("level.dat").is_file() {
            return DroppedPathInspection {
                source_path,
                original_name: original_name.clone(),
                normalized_name: original_name.clone(),
                action: DroppedPathAction::InstallWorldSave,
                display_title: format!("存档文件夹：{original_name}"),
                detail: "将导入至 saves 目录。".to_string(),
                loader_hints: Vec::new(),
                mod_version: None,
                warning: None,
            };
        }
        return DroppedPathInspection {
            source_path,
            original_name: original_name.clone(),
            normalized_name: original_name,
            action: DroppedPathAction::Ignored,
            display_title: "文件夹（非地图存档）".to_string(),
            detail: "未在目录根部找到 level.dat，已跳过。".to_string(),
            loader_hints: Vec::new(),
            mod_version: None,
            warning: None,
        };
    }

    if !path.is_file() {
        return DroppedPathInspection {
            source_path,
            original_name: original_name.clone(),
            normalized_name: original_name,
            action: DroppedPathAction::Ignored,
            display_title: "文件不存在".to_string(),
            detail: "无法访问指定路径。".to_string(),
            loader_hints: Vec::new(),
            mod_version: None,
            warning: None,
        };
    }

    let lower = original_name.to_ascii_lowercase();
    if lower.ends_with(".001") || lower.ends_with(".part1.rar") {
        return DroppedPathInspection {
            source_path,
            original_name: original_name.clone(),
            normalized_name: original_name,
            action: DroppedPathAction::UnsupportedArchive,
            display_title: "分卷压缩包".to_string(),
            detail: "检测到分卷压缩包，请先用解压软件完整解压出内部的 .jar / .zip 后再拖入。"
                .to_string(),
            loader_hints: Vec::new(),
            mod_version: None,
            warning: Some("不支持分卷压缩包".to_string()),
        };
    }

    // Read leading 16 bytes for magic signature sniffing
    let mut magic = [0u8; 16];
    let read_n = File::open(path)
        .and_then(|mut f| f.read(&mut magic))
        .unwrap_or(0);
    let head = &magic[..read_n];

    if head.starts_with(RAR_MAGIC) {
        return DroppedPathInspection {
            source_path,
            original_name: original_name.clone(),
            normalized_name: original_name,
            action: DroppedPathAction::UnsupportedArchive,
            display_title: "RAR 压缩包".to_string(),
            detail:
                "RAR 为专利格式，请先使用解压软件解压出内部的 .jar / .zip 或存档文件夹后再拖入。"
                    .to_string(),
            loader_hints: Vec::new(),
            mod_version: None,
            warning: Some("不支持直接解析 RAR".to_string()),
        };
    }
    if head.starts_with(SEVEN_Z_MAGIC) {
        return DroppedPathInspection {
            source_path,
            original_name: original_name.clone(),
            normalized_name: original_name,
            action: DroppedPathAction::UnsupportedArchive,
            display_title: "7z 压缩包".to_string(),
            detail: "请先将 7z 解压出内部的 Mod (.jar)、材质包 (.zip) 或地图文件夹后再拖入。"
                .to_string(),
            loader_hints: Vec::new(),
            mod_version: None,
            warning: Some("请先解压 7z 文件".to_string()),
        };
    }

    if !head.starts_with(ZIP_LOCAL_MAGIC) && !lower.ends_with(".jar") && !lower.ends_with(".zip") {
        return DroppedPathInspection {
            source_path,
            original_name: original_name.clone(),
            normalized_name: original_name,
            action: DroppedPathAction::Ignored,
            display_title: "非模组/资源归档".to_string(),
            detail: "文件头不是标准 ZIP/JAR 归档，已安全跳过。".to_string(),
            loader_hints: Vec::new(),
            mod_version: None,
            warning: None,
        };
    }

    match parse_archive_metadata(path, &original_name) {
        Ok((DetectedResourceKind::Mod, meta)) => {
            let is_lite = meta.loader_flags.iter().any(|l| l == "liteloader");
            let normalized = normalize_mod_filename(&original_name, is_lite);
            let renamed_warning = (normalized != strip_disabled_suffix(&original_name).0)
                .then(|| format!("已自动矫正畸形后缀为 {normalized}"));
            DroppedPathInspection {
                source_path,
                original_name,
                normalized_name: normalized,
                action: DroppedPathAction::InstallMod,
                display_title: meta.mod_name.or(meta.mod_id).unwrap_or_else(|| "Mod 模组".to_string()),
                detail: format!(
                    "Mod（{}）",
                    if meta.loader_flags.is_empty() {
                        "通用".to_string()
                    } else {
                        meta.loader_flags.join(" / ")
                    }
                ),
                loader_hints: meta.loader_flags,
                mod_version: meta.mod_version,
                warning: renamed_warning,
            }
        }
        Ok((DetectedResourceKind::OptiFineInstaller { version_hint }, _)) => DroppedPathInspection {
            source_path,
            original_name: original_name.clone(),
            normalized_name: original_name,
            action: DroppedPathAction::ModpackHint,
            display_title: match version_hint.as_deref() {
                Some(v) => format!("OptiFine 安装包 ({v})"),
                None => "OptiFine 安装包".to_string(),
            },
            detail: "检测到 OptiFine 安装包，请在「版本组件」中从本地导入。".to_string(),
            loader_hints: vec!["optifine".to_string()],
            mod_version: version_hint,
            warning: Some("请通过「版本组件」安装 OptiFine".to_string()),
        },
        Ok((DetectedResourceKind::ResourcePack { nested_prefix }, meta)) => DroppedPathInspection {
            source_path,
            original_name: original_name.clone(),
            normalized_name: original_name.clone(),
            action: DroppedPathAction::InstallResourcePack,
            display_title: meta.mod_name.unwrap_or(original_name),
            detail: "资源包".to_string(),
            loader_hints: Vec::new(),
            mod_version: meta.mod_version,
            warning: nested_prefix.map(|p| format!("含嵌套目录 {p}")),
        },
        Ok((DetectedResourceKind::ShaderPack { nested_prefix }, meta)) => DroppedPathInspection {
            source_path,
            original_name: original_name.clone(),
            normalized_name: original_name.clone(),
            action: DroppedPathAction::InstallShaderPack,
            display_title: meta.mod_name.unwrap_or(original_name),
            detail: "光影包".to_string(),
            loader_hints: Vec::new(),
            mod_version: None,
            warning: nested_prefix.map(|p| format!("含嵌套目录 {p}")),
        },
        Ok((
            DetectedResourceKind::WorldSave {
                peel_plan:
                    WorldArchivePeelPlan {
                        internal_world_root_prefix,
                        suggested_world_folder_name,
                        companion_resourcepack_entries,
                        ..
                    },
            },
            _,
        )) => {
            let peel_note = if internal_world_root_prefix.is_empty() {
                "地图存档".to_string()
            } else {
                format!("地图存档（自动提取 `{internal_world_root_prefix}`）")
            };
            let extra = if companion_resourcepack_entries.is_empty() {
                String::new()
            } else {
                format!(
                    "，附带 {} 个资源包",
                    companion_resourcepack_entries.len()
                )
            };
            DroppedPathInspection {
                source_path,
                original_name,
                normalized_name: suggested_world_folder_name.clone(),
                action: DroppedPathAction::InstallWorldSave,
                display_title: format!("存档：{suggested_world_folder_name}"),
                detail: format!("{peel_note}，将导入至 saves/{suggested_world_folder_name}{extra}。"),
                loader_hints: Vec::new(),
                mod_version: None,
                warning: None,
            }
        }
        Ok((
            DetectedResourceKind::Modpack {
                format_label,
                pack_name,
            },
            _,
        )) => DroppedPathInspection {
            source_path,
            original_name: original_name.clone(),
            normalized_name: original_name,
            action: DroppedPathAction::ModpackHint,
            display_title: format!("整合包：{pack_name}"),
            detail: format!("已识别为 {format_label}，松手后打开导入整合包窗口。"),
            loader_hints: Vec::new(),
            mod_version: None,
            warning: None,
        },
        Ok((DetectedResourceKind::DataPack, meta)) => DroppedPathInspection {
            source_path,
            original_name: original_name.clone(),
            normalized_name: original_name,
            action: DroppedPathAction::Ignored,
            display_title: format!(
                "数据包：{}",
                meta.mod_name.unwrap_or_else(|| "DataPack".to_string())
            ),
            detail: "识别为世界级数据包（含 data/ 无 assets/），需放入具体存档的 saves/<世界>/datapacks/。".to_string(),
            loader_hints: Vec::new(),
            mod_version: meta.mod_version,
            warning: None,
        },
        Ok((DetectedResourceKind::Unknown, _)) => {
            if lower.ends_with(".jar") {
                DroppedPathInspection {
                    source_path,
                    original_name: original_name.clone(),
                    normalized_name: normalize_mod_filename(&original_name, false),
                    action: DroppedPathAction::InstallMod,
                    display_title: original_name,
                    detail: "将按 Mod 导入至 mods 目录。".to_string(),
                    loader_hints: Vec::new(),
                    mod_version: None,
                    warning: Some("未检出标准清单（可能是前置库或核心插件）".to_string()),
                }
            } else {
                DroppedPathInspection {
                    source_path,
                    original_name: original_name.clone(),
                    normalized_name: original_name,
                    action: DroppedPathAction::Ignored,
                    display_title: "未知压缩包内容".to_string(),
                    detail: "归档内未检出 Mod、材质包、光影包或地图 level.dat，已安全跳过。".to_string(),
                    loader_hints: Vec::new(),
                    mod_version: None,
                    warning: None,
                }
            }
        }
        Err(err) => DroppedPathInspection {
            source_path,
            original_name: original_name.clone(),
            normalized_name: original_name,
            action: DroppedPathAction::UnsupportedArchive,
            display_title: "损坏或加密的归档文件".to_string(),
            detail: format!("解析失败：{err}"),
            loader_hints: Vec::new(),
            mod_version: None,
            warning: Some("若为加密网盘包请先输入密码解压".to_string()),
        },
    }
}
