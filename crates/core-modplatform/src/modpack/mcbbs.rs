use std::collections::HashSet;
use std::io::{Read, Seek};

use core_installer::LoaderKind;
use core_types::{AppError, AppResult, SafeJsUint};
use serde::Deserialize;
use zip::ZipArchive;

use crate::models::{ModpackFormat, ModpackOptionalFileDto};
use crate::modpack::archive_guard::{MAX_MANIFEST_JSON_BYTES, read_zip_entry_bounded};
use crate::modpack::curseforge_pack::{
    CfPackManifest, collect_folder_overrides, parse_cf_loader_stack,
};
use crate::modpack::{
    ModpackRemoteFile, ModpackRemoteSource, NormalizedModpackSpec,
    normalize_modpack_loader_version, sanitize_modpack_jvm_args,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct McbbsPackmeta {
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    addons: Vec<McbbsAddon>,
    #[serde(default)]
    files: Vec<McbbsFileEntry>,
    #[serde(default)]
    launch_info: Option<McbbsLaunchInfo>,
}

#[derive(Debug, Deserialize)]
struct McbbsAddon {
    id: String,
    version: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct McbbsFileEntry {
    #[serde(default, rename = "type")]
    file_type: String,
    #[serde(default, rename = "projectID", alias = "projectId")]
    project_id: Option<u64>,
    #[serde(default, rename = "fileID", alias = "fileId")]
    file_id: Option<u64>,
    #[serde(default = "default_true")]
    force: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct McbbsLaunchInfo {
    #[serde(default)]
    min_memory: Option<u32>,
    #[serde(default)]
    java_argument: Vec<String>,
}

/// Parses `mcbbs.packmeta` (strictly prioritized BEFORE `manifest.json`!) and merges any
/// CurseForge file list from a co-existing dual-manifest `manifest.json` while retaining
/// MCBBS `launchInfo.minMemory` and `javaArgument`.
pub fn parse_mcbbs_pack<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    root_prefix: &str,
    packmeta_entry_idx: usize,
    sibling_cf_manifest_idx: Option<usize>,
) -> AppResult<NormalizedModpackSpec> {
    let bytes = {
        let mut entry = archive
            .by_index(packmeta_entry_idx)
            .map_err(|e| AppError::Validation(format!("读取 mcbbs.packmeta 失败: {e}")))?;
        read_zip_entry_bounded(&mut entry, MAX_MANIFEST_JSON_BYTES)?
    };
    let meta: McbbsPackmeta = serde_json::from_slice(&bytes)
        .map_err(|e| AppError::Validation(format!("解析 mcbbs.packmeta 失败: {e}")))?;

    let mut mc_version = String::new();
    let mut primary_loader = LoaderKind::Vanilla;
    let mut primary_loader_version = None;
    let mut optifine_version = None;
    let mut liteloader_version = None;

    for addon in &meta.addons {
        match addon.id.trim().to_ascii_lowercase().as_str() {
            "game" | "minecraft" => mc_version = addon.version.trim().to_string(),
            "neoforge" => {
                primary_loader = LoaderKind::NeoForge;
                primary_loader_version = Some(addon.version.trim().to_string());
            }
            "forge" => {
                primary_loader = LoaderKind::Forge;
                primary_loader_version = Some(addon.version.trim().to_string());
            }
            "fabric" => {
                primary_loader = LoaderKind::Fabric;
                primary_loader_version = Some(addon.version.trim().to_string());
            }
            "quilt" => {
                primary_loader = LoaderKind::Quilt;
                primary_loader_version = Some(addon.version.trim().to_string());
            }
            "optifine" => optifine_version = Some(addon.version.trim().to_string()),
            "liteloader" => liteloader_version = Some(addon.version.trim().to_string()),
            _ => {}
        }
    }

    let mut remote_files = Vec::new();
    let mut optional_files = Vec::new();
    let mut seen_cf_pairs: HashSet<(u64, u64)> = HashSet::new();

    for f in &meta.files {
        if f.file_type.eq_ignore_ascii_case("curse")
            && let (Some(pid), Some(fid)) = (f.project_id, f.file_id)
            && seen_cf_pairs.insert((pid, fid))
        {
            if !f.force {
                optional_files.push(ModpackOptionalFileDto {
                    path: format!("curseforge:{pid}:{fid}"),
                    name: format!("CurseForge 项目 #{pid} (文件 #{fid})"),
                    summary: None,
                    size_bytes: SafeJsUint::new_saturating(0),
                    default_selected: false,
                });
            }
            remote_files.push(ModpackRemoteFile {
                target_relative_path: String::new(),
                source: ModpackRemoteSource::CurseForgeFile {
                    project_id: pid,
                    file_id: fid,
                },
                optional: !f.force,
                default_enabled: f.force,
            });
        }
    }

    // Dual-manifest merge: many Chinese MCBBS packs ship both `mcbbs.packmeta` AND `manifest.json`
    let mut overrides_folder = "overrides".to_string();
    if let Some(cf_idx) = sibling_cf_manifest_idx {
        let cf_raw = if let Ok(mut entry) = archive.by_index(cf_idx) {
            Some(read_zip_entry_bounded(&mut entry, MAX_MANIFEST_JSON_BYTES)?)
        } else {
            None
        };
        if let Some(raw) = cf_raw
            && let Ok(cf) = serde_json::from_slice::<CfPackManifest>(&raw)
        {
            if mc_version.is_empty() {
                mc_version = cf.minecraft.version.trim().to_string();
            }
            if primary_loader == LoaderKind::Vanilla && !cf.minecraft.mod_loaders.is_empty() {
                let (cf_ldr, cf_ver) =
                    parse_cf_loader_stack(&cf.minecraft.mod_loaders, &mc_version);
                primary_loader = cf_ldr;
                primary_loader_version = cf_ver;
            }
            if let Some(ovr) = cf
                .overrides
                .as_deref()
                .map(|s| s.replace('\\', "/").trim().trim_matches('/').to_string())
                .filter(|s| !s.is_empty())
            {
                overrides_folder = ovr;
            }
            for f in cf.files {
                if seen_cf_pairs.insert((f.project_id, f.file_id)) {
                    if !f.required {
                        optional_files.push(ModpackOptionalFileDto {
                            path: format!("curseforge:{}:{}", f.project_id, f.file_id),
                            name: format!(
                                "CurseForge 项目 #{} (文件 #{})",
                                f.project_id, f.file_id
                            ),
                            summary: None,
                            size_bytes: SafeJsUint::new_saturating(0),
                            default_selected: false,
                        });
                    }
                    remote_files.push(ModpackRemoteFile {
                        target_relative_path: String::new(),
                        source: ModpackRemoteSource::CurseForgeFile {
                            project_id: f.project_id,
                            file_id: f.file_id,
                        },
                        optional: !f.required,
                        default_enabled: f.required,
                    });
                }
            }
        }
    }

    if mc_version.is_empty() {
        return Err(AppError::Validation(
            "mcbbs.packmeta 缺少 game (Minecraft) 版本号".to_string(),
        ));
    }

    primary_loader_version = primary_loader_version
        .as_deref()
        .and_then(|v| normalize_modpack_loader_version(&mc_version, primary_loader, v));

    let min_memory_mb = meta
        .launch_info
        .as_ref()
        .and_then(|l| l.min_memory)
        .filter(|&m| m > 0)
        .map(|m| m.clamp(1024, 32768));
    let mut warnings = Vec::new();
    let extra_jvm_args = meta
        .launch_info
        .as_ref()
        .map(|l| l.java_argument.join(" ").trim().to_string())
        .filter(|s| !s.is_empty())
        .and_then(|raw| {
            let (cleaned, w) = sanitize_modpack_jvm_args(&raw);
            warnings.extend(w);
            cleaned
        });

    let overrides_prefix = format!("{root_prefix}{overrides_folder}/");
    let overrides = collect_folder_overrides(archive, &overrides_prefix)?;

    Ok(NormalizedModpackSpec {
        format: ModpackFormat::Mcbbs,
        name: if meta.name.trim().is_empty() {
            "MCBBS 整合包".to_string()
        } else {
            meta.name.trim().to_string()
        },
        version: if meta.version.trim().is_empty() {
            "1.0.0".to_string()
        } else {
            meta.version.trim().to_string()
        },
        author: meta.author.filter(|s| !s.trim().is_empty()),
        summary: meta.description.filter(|s| !s.trim().is_empty()),
        mc_version,
        primary_loader,
        primary_loader_version,
        optifine_version,
        liteloader_version,
        min_memory_mb,
        extra_jvm_args,
        remote_files,
        overrides,
        optional_files,
        warnings,
    })
}
