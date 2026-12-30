use std::io::{Read, Seek};

use core_installer::LoaderKind;
use core_net::is_safe_public_https_url;
use core_types::{AppError, AppResult};
use serde::Deserialize;
use zip::ZipArchive;

use crate::models::ModpackFormat;
use crate::modpack::archive_guard::{
    MAX_MANIFEST_JSON_BYTES, read_zip_entry_bounded, sanitize_archive_rel_path,
};
use crate::modpack::curseforge_pack::collect_folder_overrides;
use crate::modpack::{
    ModpackRemoteFile, ModpackRemoteSource, NormalizedModpackSpec, normalize_modpack_loader_version,
};
use crate::modrinth::encode_path_segment;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HmclModpackJson {
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    game_version: String,
}

#[derive(Debug, Deserialize)]
struct HmclPackVersionJson {
    #[serde(default)]
    patches: Vec<HmclPatch>,
}

#[derive(Debug, Deserialize)]
struct HmclPatch {
    id: String,
    #[serde(default)]
    version: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerModpackManifest {
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    file_api: String,
    #[serde(default)]
    addons: Vec<HmclPatch>,
    #[serde(default)]
    files: Vec<ServerModpackFile>,
}

#[derive(Debug, Deserialize)]
struct ServerModpackFile {
    path: String,
    #[serde(default)]
    hash: Option<String>,
}

/// Parses classic HMCL `modpack.json` (+ `minecraft/pack.json` or HMCL 3.x `minecraft/version.json` patches).
pub fn parse_hmcl_pack<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    root_prefix: &str,
    modpack_json_idx: usize,
    pack_json_idx: Option<usize>,
    version_json_idx: Option<usize>,
) -> AppResult<NormalizedModpackSpec> {
    let bytes = {
        let mut entry = archive
            .by_index(modpack_json_idx)
            .map_err(|e| AppError::Validation(format!("读取 modpack.json 失败: {e}")))?;
        read_zip_entry_bounded(&mut entry, MAX_MANIFEST_JSON_BYTES)?
    };
    let meta: HmclModpackJson = serde_json::from_slice(&bytes)
        .map_err(|e| AppError::Validation(format!("解析 HMCL modpack.json 失败: {e}")))?;

    let mut mc_version = meta.game_version.trim().to_string();
    let mut primary_loader = LoaderKind::Vanilla;
    let mut primary_loader_version = None;
    let mut optifine_version = None;
    let mut liteloader_version = None;

    // Parse HMCL 3.x `minecraft/version.json` first, then `minecraft/pack.json` (both may carry `patches[]`).
    for candidate_idx in [version_json_idx, pack_json_idx].into_iter().flatten() {
        if let Ok(mut entry) = archive.by_index(candidate_idx)
            && let Ok(pbytes) = read_zip_entry_bounded(&mut entry, MAX_MANIFEST_JSON_BYTES)
            && let Ok(pack_ver) = serde_json::from_slice::<HmclPackVersionJson>(&pbytes)
        {
            apply_hmcl_patches(
                &pack_ver.patches,
                &mut mc_version,
                &mut primary_loader,
                &mut primary_loader_version,
                &mut optifine_version,
                &mut liteloader_version,
            );
        }
    }

    if mc_version.is_empty() {
        return Err(AppError::Validation(
            "HMCL modpack.json 缺少 gameVersion".to_string(),
        ));
    }

    primary_loader_version = primary_loader_version
        .as_deref()
        .and_then(|v| normalize_modpack_loader_version(&mc_version, primary_loader, v));

    let mc_prefix = format!("{root_prefix}minecraft/");
    let mut overrides = collect_folder_overrides(archive, &mc_prefix)?;
    // Exclude HMCL's internal `pack.json` & `version.json` metadata files from overrides
    overrides.retain(|o| {
        !o.relative_path.eq_ignore_ascii_case("pack.json")
            && !o.relative_path.eq_ignore_ascii_case("version.json")
    });

    Ok(NormalizedModpackSpec {
        format: ModpackFormat::Hmcl,
        name: if meta.name.trim().is_empty() {
            "HMCL 整合包".to_string()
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
        min_memory_mb: None,
        extra_jvm_args: None,
        remote_files: Vec::new(),
        overrides,
        optional_files: Vec::new(),
        warnings: Vec::new(),
    })
}

/// Parses HMCL `server-manifest.json` remote server modpack.
pub fn parse_hmcl_server_manifest<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    root_prefix: &str,
    entry_idx: usize,
) -> AppResult<NormalizedModpackSpec> {
    let bytes = {
        let mut entry = archive
            .by_index(entry_idx)
            .map_err(|e| AppError::Validation(format!("读取 server-manifest.json 失败: {e}")))?;
        read_zip_entry_bounded(&mut entry, MAX_MANIFEST_JSON_BYTES)?
    };
    let meta: ServerModpackManifest = serde_json::from_slice(&bytes)
        .map_err(|e| AppError::Validation(format!("解析 server-manifest.json 失败: {e}")))?;

    let mut mc_version = String::new();
    let mut primary_loader = LoaderKind::Vanilla;
    let mut primary_loader_version = None;
    let mut optifine_version = None;
    let mut liteloader_version = None;

    apply_hmcl_patches(
        &meta.addons,
        &mut mc_version,
        &mut primary_loader,
        &mut primary_loader_version,
        &mut optifine_version,
        &mut liteloader_version,
    );

    if mc_version.is_empty() {
        return Err(AppError::Validation(
            "server-manifest.json 缺少 game 版本号".to_string(),
        ));
    }

    primary_loader_version = primary_loader_version
        .as_deref()
        .and_then(|v| normalize_modpack_loader_version(&mc_version, primary_loader, v));

    let mut remote_files = Vec::new();
    let mut warnings = Vec::new();
    let api_root = meta.file_api.trim().trim_end_matches('/');
    if api_root.is_empty() {
        if !meta.files.is_empty() {
            warnings.push(
                "HMCL server-manifest.json 未提供 fileApi 根地址，已跳过远端文件清单。".to_string(),
            );
        }
    } else {
        for f in meta.files {
            let clean = sanitize_archive_rel_path(&f.path)?;
            let encoded_path = clean
                .split('/')
                .map(encode_path_segment)
                .collect::<Vec<_>>()
                .join("/");
            let url = format!("{api_root}/overrides/{encoded_path}");
            if !is_safe_public_https_url(&url) {
                warnings.push(format!("已跳过非公网 HTTPS 远端文件 ({clean}): {url}"));
                continue;
            }
            remote_files.push(ModpackRemoteFile {
                target_relative_path: clean,
                source: ModpackRemoteSource::DirectUrls {
                    urls: vec![url],
                    sha1: f
                        .hash
                        .map(|h| h.trim().to_ascii_lowercase())
                        .filter(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit())),
                    sha512: None,
                    size: 0,
                },
                optional: false,
                default_enabled: true,
            });
        }
    }

    let overrides_prefix = format!("{root_prefix}overrides/");
    let overrides = collect_folder_overrides(archive, &overrides_prefix)?;

    Ok(NormalizedModpackSpec {
        format: ModpackFormat::Hmcl,
        name: if meta.name.trim().is_empty() {
            "HMCL 服务器整合包".to_string()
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
        min_memory_mb: None,
        extra_jvm_args: None,
        remote_files,
        overrides,
        optional_files: Vec::new(),
        warnings,
    })
}

fn apply_hmcl_patches(
    patches: &[HmclPatch],
    mc_version: &mut String,
    primary_loader: &mut LoaderKind,
    primary_loader_version: &mut Option<String>,
    optifine_version: &mut Option<String>,
    liteloader_version: &mut Option<String>,
) {
    for p in patches {
        let ver = p.version.trim();
        if ver.is_empty() {
            continue;
        }
        match p.id.trim().to_ascii_lowercase().as_str() {
            "game" | "minecraft" => *mc_version = ver.to_string(),
            "neoforge" => {
                *primary_loader = LoaderKind::NeoForge;
                *primary_loader_version = Some(ver.to_string());
            }
            "forge" => {
                *primary_loader = LoaderKind::Forge;
                *primary_loader_version = Some(ver.to_string());
            }
            "fabric" => {
                *primary_loader = LoaderKind::Fabric;
                *primary_loader_version = Some(ver.to_string());
            }
            "quilt" => {
                *primary_loader = LoaderKind::Quilt;
                *primary_loader_version = Some(ver.to_string());
            }
            "optifine" => *optifine_version = Some(ver.to_string()),
            "liteloader" => *liteloader_version = Some(ver.to_string()),
            _ => {}
        }
    }
}
