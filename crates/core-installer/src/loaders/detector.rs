use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use core_types::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;
use zip::ZipArchive;

use crate::component::LoaderKind;
use crate::loaders::optifine::parse_optifine_installer_jar;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DetectedLocalLoader {
    pub loader: LoaderKind,
    pub mc_version: String,
    pub loader_version: String,
    pub is_modern_spec: bool,
    pub optifine_buildof: Option<String>,
}

/// Strictly ordered offline local installer sniffer (Stage 4-A responsibility chain):
/// `NeoForge -> Forge -> OptiFine` (NEVER put Forge before NeoForge because 1.20.1 NeoForge
/// shares `"spec"` + `"profile": "forge"` and is distinguished by `META-INF/NEOFORGE.RSA`!).
pub fn detect_local_loader_jar(jar_path: &Path) -> AppResult<DetectedLocalLoader> {
    let f = File::open(jar_path)
        .map_err(|e| AppError::io(format!("打开本地安装包 {}", jar_path.display()), e))?;
    let mut archive = ZipArchive::new(BufReader::new(f))
        .map_err(|e| AppError::Validation(format!("不是有效的 JAR/ZIP 安装包: {e}")))?;

    let has_neoforge_rsa = archive.by_name("META-INF/NEOFORGE.RSA").is_ok();

    if let Ok(mut entry) = archive.by_name("install_profile.json") {
        let mut raw = String::new();
        entry
            .read_to_string(&mut raw)
            .map_err(|e| AppError::io("读取 install_profile.json", e))?;
        let val: serde_json::Value = serde_json::from_str(&raw)?;
        let obj = val.as_object().ok_or_else(|| {
            AppError::Internal("install_profile.json 根节点不是有效 JSON 对象".to_string())
        })?;

        let profile_name = obj
            .get("profile")
            .and_then(|v| v.as_str())
            .unwrap_or_default();

        // 1. NeoForge (both 1.20.1 fork with NEOFORGE.RSA / "neoforge" text and 1.20.2+/26.x modern)
        if profile_name.eq_ignore_ascii_case("neoforge")
            || (profile_name.eq_ignore_ascii_case("forge")
                && (has_neoforge_rsa || raw.to_ascii_lowercase().contains("neoforge")))
        {
            let mc = obj
                .get("minecraft")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let raw_ver = obj
                .get("version")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let clean_ver = raw_ver
                .strip_prefix("neoforge-")
                .or_else(|| raw_ver.strip_prefix(&format!("{mc}-forge-")))
                .unwrap_or(raw_ver)
                .to_string();
            return Ok(DetectedLocalLoader {
                loader: LoaderKind::NeoForge,
                mc_version: mc,
                loader_version: clean_ver,
                is_modern_spec: true,
                optifine_buildof: None,
            });
        }

        // 2. Modern Forge (`"spec"` top-level key — covers 1.12.2-2851+ and 1.13 ~ 1.21+)
        if obj.contains_key("spec") {
            let mc = obj
                .get("minecraft")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let raw_ver = obj
                .get("version")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let clean_ver = raw_ver
                .strip_prefix(&format!("{mc}-forge-"))
                .unwrap_or(raw_ver)
                .to_string();
            return Ok(DetectedLocalLoader {
                loader: LoaderKind::Forge,
                mc_version: mc,
                loader_version: clean_ver,
                is_modern_spec: true,
                optifine_buildof: None,
            });
        }

        // 3. Legacy Forge (`"install"` + `"versionInfo"` — 1.5.2 ~ 1.12.2-2847)
        if let Some(install_obj) = obj.get("install").and_then(|v| v.as_object())
            && obj.contains_key("versionInfo")
        {
            let mc = install_obj
                .get("minecraft")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let raw_ver = install_obj
                .get("version")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let clean_ver = raw_ver
                .strip_prefix(&format!("forge {mc}-"))
                .or_else(|| raw_ver.strip_prefix(&format!("{mc}-forge-")))
                .unwrap_or(raw_ver)
                .to_string();
            return Ok(DetectedLocalLoader {
                loader: LoaderKind::Forge,
                mc_version: mc,
                loader_version: clean_ver,
                is_modern_spec: false,
                optifine_buildof: None,
            });
        }
    }

    drop(archive);

    // 4. OptiFine (`Config.class` / `net/optifine/Config.class` / `notch/net/optifine/Config.class`)
    if let Ok(of_meta) = parse_optifine_installer_jar(jar_path) {
        let loader_version = of_meta.full_version_id();
        let mc_version = match of_meta.mc_version.as_str() {
            "1.8.0" => "1.8".to_string(),
            "1.9.0" => "1.9".to_string(),
            _ => of_meta.mc_version,
        };
        return Ok(DetectedLocalLoader {
            loader: LoaderKind::OptiFine,
            mc_version,
            loader_version,
            is_modern_spec: false,
            optifine_buildof: of_meta.buildof,
        });
    }

    Err(AppError::Validation(
        "无法识别该安装包（目前支持 Forge、NeoForge 与 OptiFine 官方安装包 JAR）".to_string(),
    ))
}
