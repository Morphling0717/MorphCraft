use std::io::{Read, Seek};

use core_installer::LoaderKind;
use core_types::{AppError, AppResult};
use serde::Deserialize;
use zip::ZipArchive;

use crate::models::ModpackFormat;
use crate::modpack::archive_guard::{MAX_MANIFEST_JSON_BYTES, read_zip_entry_bounded};
use crate::modpack::curseforge_pack::collect_folder_overrides;
use crate::modpack::{
    NormalizedModpackSpec, normalize_modpack_loader_version, sanitize_modpack_jvm_args,
};

#[derive(Debug, Deserialize)]
struct MmcPackJson {
    #[serde(default)]
    components: Vec<MmcComponent>,
}

#[derive(Debug, Deserialize)]
struct MmcComponent {
    uid: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    disabled: bool,
}

/// Parses MultiMC / Prism Launcher `mmc-pack.json` + optional `instance.cfg`,
/// adapting automatically to both `.minecraft/` and `minecraft/` internal roots.
pub fn parse_multimc_pack<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    root_prefix: &str,
    mmc_pack_idx: usize,
    instance_cfg_idx: Option<usize>,
) -> AppResult<NormalizedModpackSpec> {
    let bytes = {
        let mut entry = archive
            .by_index(mmc_pack_idx)
            .map_err(|e| AppError::Validation(format!("读取 mmc-pack.json 失败: {e}")))?;
        read_zip_entry_bounded(&mut entry, MAX_MANIFEST_JSON_BYTES)?
    };
    let pack: MmcPackJson = serde_json::from_slice(&bytes)
        .map_err(|e| AppError::Validation(format!("解析 mmc-pack.json 失败: {e}")))?;

    let mut mc_version = String::new();
    let mut primary_loader = LoaderKind::Vanilla;
    let mut primary_loader_version = None;
    let mut optifine_version = None;
    let mut liteloader_version = None;

    for comp in pack.components.into_iter().filter(|c| !c.disabled) {
        let ver = comp.version.trim().to_string();
        if ver.is_empty() {
            continue;
        }
        match comp.uid.as_str() {
            "net.minecraft" => mc_version = ver,
            "net.neoforged" => {
                primary_loader = LoaderKind::NeoForge;
                primary_loader_version = Some(ver);
            }
            "net.minecraftforge" => {
                primary_loader = LoaderKind::Forge;
                primary_loader_version = Some(ver);
            }
            "net.fabricmc.fabric-loader" => {
                primary_loader = LoaderKind::Fabric;
                primary_loader_version = Some(ver);
            }
            "org.quiltmc.quilt-loader" => {
                primary_loader = LoaderKind::Quilt;
                primary_loader_version = Some(ver);
            }
            "optifine.OptiFine" => optifine_version = Some(ver),
            "com.mumfrey.liteloader" => liteloader_version = Some(ver),
            _ => {}
        }
    }

    if mc_version.is_empty() {
        return Err(AppError::Validation(
            "mmc-pack.json 缺少 net.minecraft 核心组件版本".to_string(),
        ));
    }

    primary_loader_version = primary_loader_version
        .as_deref()
        .and_then(|v| normalize_modpack_loader_version(&mc_version, primary_loader, v));

    // Parse optional `instance.cfg` INI metadata (name, JvmArgs, OverrideJavaArgs, MaxMemAlloc > MinMemAlloc)
    let mut name = String::new();
    let mut max_mem_alloc: Option<u32> = None;
    let mut min_mem_alloc: Option<u32> = None;
    let mut raw_extra_jvm_args = None;
    let mut override_java_args: Option<bool> = None;
    if let Some(cfg_idx) = instance_cfg_idx
        && let Ok(mut e) = archive.by_index(cfg_idx)
        && let Ok(cfg_bytes) = read_zip_entry_bounded(&mut e, 1024 * 1024)
    {
        let cfg_text = String::from_utf8_lossy(&cfg_bytes);
        for line in cfg_text.lines() {
            let trimmed = line.trim();
            if let Some((k, v)) = trimmed.split_once('=') {
                let key = k.trim();
                let val = v.trim();
                match key {
                    "name" if !val.is_empty() => name = val.to_string(),
                    "JvmArgs" if !val.is_empty() => raw_extra_jvm_args = Some(val.to_string()),
                    "OverrideJavaArgs" => {
                        if val.eq_ignore_ascii_case("true") {
                            override_java_args = Some(true);
                        } else if val.eq_ignore_ascii_case("false") {
                            override_java_args = Some(false);
                        }
                    }
                    "MaxMemAlloc" => {
                        if let Ok(mb) = val.parse::<u32>()
                            && mb > 0
                        {
                            max_mem_alloc = Some(mb);
                        }
                    }
                    "MinMemAlloc" => {
                        if let Ok(mb) = val.parse::<u32>()
                            && mb > 0
                        {
                            min_mem_alloc = Some(mb);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let min_memory_mb = max_mem_alloc
        .or(min_mem_alloc)
        .map(|m| m.clamp(1024, 32768));
    let mut warnings = Vec::new();
    let extra_jvm_args = if override_java_args == Some(false) {
        None
    } else {
        raw_extra_jvm_args.and_then(|raw| {
            let (cleaned, w) = sanitize_modpack_jvm_args(&raw);
            warnings.extend(w);
            cleaned
        })
    };

    if name.is_empty() {
        name = root_prefix
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("MultiMC 整合包")
            .to_string();
    }

    // Adapt to `.minecraft/` or `minecraft/` root folder inside the MultiMC/Prism zip
    let dot_mc_prefix = format!("{root_prefix}.minecraft/");
    let plain_mc_prefix = format!("{root_prefix}minecraft/");
    let mut overrides = collect_folder_overrides(archive, &dot_mc_prefix)?;
    if overrides.is_empty() {
        overrides = collect_folder_overrides(archive, &plain_mc_prefix)?;
    }

    Ok(NormalizedModpackSpec {
        format: ModpackFormat::MultiMc,
        name,
        version: "1.0.0".to_string(),
        author: None,
        summary: None,
        mc_version,
        primary_loader,
        primary_loader_version,
        optifine_version,
        liteloader_version,
        min_memory_mb,
        extra_jvm_args,
        remote_files: Vec::new(),
        overrides,
        optional_files: Vec::new(),
        warnings,
    })
}
