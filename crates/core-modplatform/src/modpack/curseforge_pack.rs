use std::collections::BTreeMap;
use std::io::{Read, Seek};

use core_installer::LoaderKind;
use core_types::{AppError, AppResult, SafeJsUint};
use serde::Deserialize;
use zip::ZipArchive;

use crate::models::{ModpackFormat, ModpackOptionalFileDto};
use crate::modpack::archive_guard::{
    MAX_MANIFEST_JSON_BYTES, classify_cas_domain_for_override, decode_zip_entry_name,
    is_zip_entry_symlink, read_zip_entry_bounded, sanitize_archive_rel_path,
};
use crate::modpack::{
    ModpackOverrideEntry, ModpackRemoteFile, ModpackRemoteSource, NormalizedModpackSpec,
    normalize_modpack_loader_version, strip_prefix_ascii_ci,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CfPackManifest {
    #[serde(default)]
    pub manifest_type: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub overrides: Option<String>,
    pub minecraft: CfPackMinecraft,
    #[serde(default)]
    pub files: Vec<CfPackFileEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CfPackMinecraft {
    pub version: String,
    #[serde(default)]
    pub mod_loaders: Vec<CfPackLoaderEntry>,
    #[serde(default)]
    pub recommended_ram: Option<u32>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CfPackLoaderEntry {
    pub id: String,
    #[serde(default)]
    pub primary: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CfPackFileEntry {
    #[serde(rename = "projectID", alias = "projectId")]
    pub project_id: u64,
    #[serde(rename = "fileID", alias = "fileId")]
    pub file_id: u64,
    #[serde(default = "default_true")]
    pub required: bool,
}

fn default_true() -> bool {
    true
}

pub fn parse_curseforge_pack<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    root_prefix: &str,
    manifest_entry_idx: usize,
) -> AppResult<NormalizedModpackSpec> {
    let bytes = {
        let mut entry = archive
            .by_index(manifest_entry_idx)
            .map_err(|e| AppError::Validation(format!("读取 manifest.json 失败: {e}")))?;
        read_zip_entry_bounded(&mut entry, MAX_MANIFEST_JSON_BYTES)?
    };
    let manifest: CfPackManifest = serde_json::from_slice(&bytes)
        .map_err(|e| AppError::Validation(format!("解析 CurseForge manifest.json 失败: {e}")))?;

    if !manifest.manifest_type.is_empty()
        && !manifest
            .manifest_type
            .eq_ignore_ascii_case("minecraftModpack")
    {
        return Err(AppError::Validation(format!(
            "非 Minecraft 整合包 manifestType: {}",
            manifest.manifest_type
        )));
    }

    let mc_version = manifest.minecraft.version.trim().to_string();
    let (primary_loader, primary_loader_version) =
        parse_cf_loader_stack(&manifest.minecraft.mod_loaders, &mc_version);

    let mut remote_files = Vec::new();
    let mut optional_files = Vec::new();

    for f in manifest.files {
        let key = format!("curseforge:{}:{}", f.project_id, f.file_id);
        if !f.required {
            optional_files.push(ModpackOptionalFileDto {
                path: key.clone(),
                name: format!("CurseForge 项目 #{} (文件 #{})", f.project_id, f.file_id),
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

    let overrides_folder = manifest
        .overrides
        .as_deref()
        .map(|s| s.replace('\\', "/").trim().trim_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "overrides".to_string());
    let overrides_prefix = format!("{root_prefix}{overrides_folder}/");
    let overrides = collect_folder_overrides(archive, &overrides_prefix)?;

    Ok(NormalizedModpackSpec {
        format: ModpackFormat::CurseForge,
        name: if manifest.name.trim().is_empty() {
            "CurseForge 整合包".to_string()
        } else {
            manifest.name.trim().to_string()
        },
        version: if manifest.version.trim().is_empty() {
            "1.0.0".to_string()
        } else {
            manifest.version.trim().to_string()
        },
        author: manifest.author.filter(|s| !s.trim().is_empty()),
        summary: None,
        mc_version,
        primary_loader,
        primary_loader_version,
        optifine_version: None,
        liteloader_version: None,
        min_memory_mb: manifest
            .minecraft
            .recommended_ram
            .map(|m| m.clamp(1024, 32768)),
        extra_jvm_args: None,
        remote_files,
        overrides,
        optional_files,
        warnings: Vec::new(),
    })
}

pub(crate) fn parse_cf_loader_stack(
    loaders: &[CfPackLoaderEntry],
    mc_version: &str,
) -> (LoaderKind, Option<String>) {
    let chosen = loaders
        .iter()
        .find(|l| l.primary)
        .or_else(|| loaders.first());
    let Some(entry) = chosen else {
        return (LoaderKind::Vanilla, None);
    };
    parse_loader_id_string(&entry.id, mc_version)
}

pub(crate) fn parse_loader_id_string(raw: &str, mc_version: &str) -> (LoaderKind, Option<String>) {
    let trimmed = raw.trim();
    if let Some(v) = strip_prefix_ascii_ci(trimmed, "neoforge-") {
        let norm = normalize_modpack_loader_version(mc_version, LoaderKind::NeoForge, v);
        (LoaderKind::NeoForge, norm)
    } else if let Some(v) = strip_prefix_ascii_ci(trimmed, "forge-") {
        let norm = normalize_modpack_loader_version(mc_version, LoaderKind::Forge, v);
        (LoaderKind::Forge, norm)
    } else if let Some(v) = strip_prefix_ascii_ci(trimmed, "fabric-") {
        let norm = normalize_modpack_loader_version(mc_version, LoaderKind::Fabric, v);
        (LoaderKind::Fabric, norm)
    } else if let Some(v) = strip_prefix_ascii_ci(trimmed, "quilt-") {
        let norm = normalize_modpack_loader_version(mc_version, LoaderKind::Quilt, v);
        (LoaderKind::Quilt, norm)
    } else {
        (LoaderKind::Vanilla, None)
    }
}

pub(crate) fn collect_folder_overrides<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    prefix: &str,
) -> AppResult<Vec<ModpackOverrideEntry>> {
    let mut map: BTreeMap<String, ModpackOverrideEntry> = BTreeMap::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| AppError::Validation(format!("读取整合包覆写目录失败: {e}")))?;
        let decoded_name = decode_zip_entry_name(&entry);
        let norm_name = decoded_name.replace('\\', "/");
        if entry.is_dir() || norm_name.ends_with('/') {
            continue;
        }
        if let Some(sub) = norm_name
            .strip_prefix(prefix)
            .or_else(|| strip_prefix_ascii_ci(&norm_name, prefix))
        {
            if sub.is_empty() {
                continue;
            }
            if is_zip_entry_symlink(&entry) {
                return Err(AppError::InvalidPath {
                    path: decoded_name,
                    reason: "整合包禁止包含符号链接条目".to_string(),
                });
            }
            let clean = sanitize_archive_rel_path(sub)?;
            let route_to_cas = classify_cas_domain_for_override(&clean).is_some();
            map.insert(
                clean.to_ascii_lowercase(),
                ModpackOverrideEntry {
                    relative_path: clean,
                    zip_entry_name: decoded_name,
                    zip_index: i,
                    uncompressed_size: entry.size(),
                    route_to_cas,
                },
            );
        }
    }
    Ok(map.into_values().collect())
}
