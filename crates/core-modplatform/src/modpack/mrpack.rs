use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek};

use core_installer::LoaderKind;
use core_net::is_safe_public_https_url;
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
struct MrpackIndex {
    #[serde(default)]
    game: String,
    #[serde(default)]
    version_id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    files: Vec<MrpackFile>,
    #[serde(default)]
    dependencies: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MrpackFile {
    path: String,
    #[serde(default)]
    hashes: MrpackHashes,
    #[serde(default)]
    env: Option<MrpackEnv>,
    #[serde(default)]
    downloads: Vec<String>,
    #[serde(default)]
    file_size: u64,
}

#[derive(Debug, Default, Deserialize)]
struct MrpackHashes {
    #[serde(default)]
    sha1: Option<String>,
    #[serde(default)]
    sha512: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MrpackEnv {
    #[serde(default)]
    client: String,
}

pub fn parse_mrpack<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    root_prefix: &str,
    index_entry_idx: usize,
) -> AppResult<NormalizedModpackSpec> {
    let index_bytes = {
        let mut entry = archive
            .by_index(index_entry_idx)
            .map_err(|e| AppError::Validation(format!("读取 modrinth.index.json 失败: {e}")))?;
        read_zip_entry_bounded(&mut entry, MAX_MANIFEST_JSON_BYTES)?
    };

    let idx: MrpackIndex = serde_json::from_slice(&index_bytes)
        .map_err(|e| AppError::Validation(format!("解析 modrinth.index.json 失败: {e}")))?;

    if !idx.game.is_empty() && !idx.game.eq_ignore_ascii_case("minecraft") {
        return Err(AppError::Validation(format!(
            "不支持的非 Minecraft .mrpack 游戏标识: {}",
            idx.game
        )));
    }

    let mc_version = idx
        .dependencies
        .get("minecraft")
        .cloned()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::Validation(".mrpack 缺少 minecraft 核心版本声明".to_string()))?;

    let (primary_loader, raw_loader_ver) = if let Some(v) = idx.dependencies.get("neoforge") {
        (LoaderKind::NeoForge, Some(v.as_str()))
    } else if let Some(v) = idx.dependencies.get("forge") {
        (LoaderKind::Forge, Some(v.as_str()))
    } else if let Some(v) = idx.dependencies.get("quilt-loader") {
        (LoaderKind::Quilt, Some(v.as_str()))
    } else if let Some(v) = idx.dependencies.get("fabric-loader") {
        (LoaderKind::Fabric, Some(v.as_str()))
    } else {
        (LoaderKind::Vanilla, None)
    };
    let primary_loader_version = raw_loader_ver
        .and_then(|v| normalize_modpack_loader_version(&mc_version, primary_loader, v));

    let mut remote_files = Vec::new();
    let mut optional_files = Vec::new();
    let mut warnings = Vec::new();

    for f in idx.files {
        let client_env = f
            .env
            .as_ref()
            .map(|e| e.client.trim().to_ascii_lowercase())
            .unwrap_or_else(|| "required".to_string());
        if client_env == "unsupported" {
            continue;
        }
        let is_optional = client_env == "optional";
        let clean_path = sanitize_archive_rel_path(&f.path)?;

        let clean_sha1 = f
            .hashes
            .sha1
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        let clean_sha512 = f
            .hashes
            .sha512
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| s.len() == 128 && s.bytes().all(|b| b.is_ascii_hexdigit()));

        // Security guard: block http://, file://, loopback, and private RFC1918 URLs (SSRF)!
        // Note: Modrinth `.mrpack` v1 legally allows `"downloads": []` for third-party-restricted
        // files as long as a valid content hash (`sha1`/`sha512`) is provided for CAS/watcher capture.
        let mut safe_urls = Vec::new();
        for u in &f.downloads {
            if is_safe_public_https_url(u) {
                safe_urls.push(u.clone());
            } else {
                warnings.push(format!("已拦截不安全下载链接 ({clean_path}): {u}"));
            }
        }
        if safe_urls.is_empty() {
            if !f.downloads.is_empty() {
                return Err(AppError::Validation(format!(
                    "安全拦截：.mrpack 文件 '{clean_path}' 不包含合法公网 HTTPS 下载地址"
                )));
            }
            if clean_sha1.is_none() && clean_sha512.is_none() {
                return Err(AppError::Validation(format!(
                    ".mrpack 受限文件 '{clean_path}' 同时缺少下载地址与校验哈希"
                )));
            }
        }

        if is_optional {
            let display_name = clean_path
                .rsplit('/')
                .next()
                .unwrap_or(&clean_path)
                .to_string();
            optional_files.push(ModpackOptionalFileDto {
                path: clean_path.clone(),
                name: display_name,
                summary: None,
                size_bytes: SafeJsUint::new_saturating(f.file_size),
                default_selected: true,
            });
        }

        remote_files.push(ModpackRemoteFile {
            target_relative_path: clean_path,
            source: ModpackRemoteSource::DirectUrls {
                urls: safe_urls,
                sha1: clean_sha1,
                sha512: clean_sha512,
                size: f.file_size,
            },
            optional: is_optional,
            default_enabled: true,
        });
    }

    // Two-pass deterministic BTreeMap merge:
    // Pass 1 collects `overrides/`; Pass 2 collects `client-overrides/` OVERWRITING identical paths
    // regardless of physical ZIP entry order (eliminating Modrinth App's upstream order bug!).
    // `server-overrides/` is strictly ignored!
    let base_prefix = format!("{root_prefix}overrides/");
    let client_prefix = format!("{root_prefix}client-overrides/");
    let server_prefix = format!("{root_prefix}server-overrides/");

    let mut pass1 = Vec::new();
    let mut pass2 = Vec::new();

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| AppError::Validation(format!("读取 .mrpack 条目失败: {e}")))?;
        let decoded_name = decode_zip_entry_name(&entry);
        let norm_name = decoded_name.replace('\\', "/");
        if entry.is_dir() || norm_name.ends_with('/') {
            continue;
        }
        if strip_prefix_ascii_ci(&norm_name, &server_prefix).is_some() {
            continue;
        }
        if is_zip_entry_symlink(&entry) {
            return Err(AppError::InvalidPath {
                path: decoded_name,
                reason: "整合包禁止包含符号链接条目".to_string(),
            });
        }
        if let Some(sub) = norm_name
            .strip_prefix(&base_prefix)
            .or_else(|| strip_prefix_ascii_ci(&norm_name, &base_prefix))
        {
            if !sub.is_empty() {
                let clean = sanitize_archive_rel_path(sub)?;
                pass1.push((clean, decoded_name, i, entry.size()));
            }
        } else if let Some(sub) = norm_name
            .strip_prefix(&client_prefix)
            .or_else(|| strip_prefix_ascii_ci(&norm_name, &client_prefix))
            && !sub.is_empty()
        {
            let clean = sanitize_archive_rel_path(sub)?;
            pass2.push((clean, decoded_name, i, entry.size()));
        }
    }

    let mut override_map: BTreeMap<String, ModpackOverrideEntry> = BTreeMap::new();
    for (rel, zip_name, zip_index, sz) in pass1.into_iter().chain(pass2) {
        let route_to_cas = classify_cas_domain_for_override(&rel).is_some();
        override_map.insert(
            rel.to_ascii_lowercase(),
            ModpackOverrideEntry {
                relative_path: rel,
                zip_entry_name: zip_name,
                zip_index,
                uncompressed_size: sz,
                route_to_cas,
            },
        );
    }

    let name = if idx.name.trim().is_empty() {
        "Modrinth 整合包".to_string()
    } else {
        idx.name.trim().to_string()
    };
    let version = if idx.version_id.trim().is_empty() {
        "1.0.0".to_string()
    } else {
        idx.version_id.trim().to_string()
    };

    Ok(NormalizedModpackSpec {
        format: ModpackFormat::Mrpack,
        name,
        version,
        author: None,
        summary: idx.summary.filter(|s| !s.trim().is_empty()),
        mc_version,
        primary_loader,
        primary_loader_version,
        optifine_version: None,
        liteloader_version: None,
        min_memory_mb: None,
        extra_jvm_args: None,
        remote_files,
        overrides: override_map.into_values().collect(),
        optional_files,
        warnings,
    })
}
