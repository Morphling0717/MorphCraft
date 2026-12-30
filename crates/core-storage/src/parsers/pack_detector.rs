use std::collections::BTreeSet;

use crate::cas::ParsedBlobMetadata;
use crate::parsers::lenient_json::parse_lenient_json;
use crate::parsers::lenient_zip::LenientZipReader;
use crate::parsers::mod_metadata::DetectedResourceKind;

const MAX_ICON_READ_BYTES: usize = 2 * 1024 * 1024;

/// Detects Modrinth (`.mrpack`), CurseForge, Prism/MultiMC, MCBBS, and HMCL modpack archives,
/// supporting both root-level manifests and single-folder wrapper directories (`<Outer>/...`).
pub fn detect_modpack_archive(
    zip: &mut LenientZipReader,
    filename_hint: &str,
) -> Option<DetectedResourceKind> {
    let entries: Vec<String> = zip.entry_names().to_vec();

    let mut candidate_prefixes: Vec<String> = vec![String::new()];
    let mut top_dirs: BTreeSet<String> = BTreeSet::new();
    for name in &entries {
        if let Some((first, _)) = name.split_once('/')
            && !first.is_empty()
            && !first.eq_ignore_ascii_case("__MACOSX")
        {
            top_dirs.insert(format!("{first}/"));
        }
    }
    if top_dirs.len() == 1
        && let Some(only) = top_dirs.into_iter().next()
    {
        candidate_prefixes.push(only);
    }

    for prefix in &candidate_prefixes {
        let mr_path = format!("{prefix}modrinth.index.json");
        if let Some(raw) = zip.read_entry_string(&mr_path, 512 * 1024)
            && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
        {
            let name = val
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(filename_hint)
                .to_string();
            return Some(DetectedResourceKind::Modpack {
                format_label: "Modrinth (.mrpack)".to_string(),
                pack_name: name,
            });
        }

        let mcbbs_path = format!("{prefix}mcbbs.packmeta");
        if let Some(raw) = zip.read_entry_string(&mcbbs_path, 512 * 1024)
            && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
        {
            let name = val
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(filename_hint)
                .to_string();
            return Some(DetectedResourceKind::Modpack {
                format_label: "MCBBS / HMCL 整合包".to_string(),
                pack_name: name,
            });
        }

        let mmc_path = format!("{prefix}mmc-pack.json");
        if zip.has_entry(&mmc_path) {
            return Some(DetectedResourceKind::Modpack {
                format_label: "Prism / MultiMC 实例包".to_string(),
                pack_name: filename_hint.to_string(),
            });
        }

        let cf_path = format!("{prefix}manifest.json");
        if let Some(raw) = zip.read_entry_string(&cf_path, 512 * 1024)
            && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
            && val.get("minecraft").is_some()
            && val.get("files").and_then(|f| f.as_array()).is_some()
        {
            let name = val
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(filename_hint)
                .to_string();
            return Some(DetectedResourceKind::Modpack {
                format_label: "CurseForge 整合包".to_string(),
                pack_name: name,
            });
        }

        let hmcl_srv_path = format!("{prefix}server-manifest.json");
        if let Some(raw) = zip.read_entry_string(&hmcl_srv_path, 512 * 1024)
            && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
            && (val.get("addons").and_then(|v| v.as_array()).is_some()
                || val.get("files").and_then(|v| v.as_array()).is_some())
        {
            let name = val
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(filename_hint)
                .to_string();
            return Some(DetectedResourceKind::Modpack {
                format_label: "HMCL 服务端整合包".to_string(),
                pack_name: name,
            });
        }

        let hmcl_path = format!("{prefix}modpack.json");
        if let Some(raw) = zip.read_entry_string(&hmcl_path, 512 * 1024)
            && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
            && (val.get("gameVersion").and_then(|v| v.as_str()).is_some()
                || val.get("fileApi").and_then(|v| v.as_str()).is_some()
                || entries
                    .iter()
                    .any(|e| e.starts_with(&format!("{prefix}minecraft/"))))
        {
            let name = val
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(filename_hint)
                .to_string();
            return Some(DetectedResourceKind::Modpack {
                format_label: "HMCL 整合包".to_string(),
                pack_name: name,
            });
        }
    }
    None
}

/// Detects ShaderPack structure (`shaders/*.fsh|*.vsh|*.gsh|shaders.properties`),
/// supporting both root-level and single-folder wrapper archives.
pub fn detect_shaderpack_prefix(entries: &[String]) -> Option<Option<String>> {
    let is_shader_entry = |rel: &str| {
        rel.starts_with("shaders/")
            && (rel.ends_with(".fsh")
                || rel.ends_with(".vsh")
                || rel.ends_with(".gsh")
                || rel.ends_with("shaders.properties"))
    };
    if entries.iter().any(|e| is_shader_entry(e)) {
        return Some(None);
    }
    for e in entries {
        if let Some((first, rest)) = e.split_once('/')
            && !first.is_empty()
            && is_shader_entry(rest)
        {
            return Some(Some(format!("{first}/")));
        }
    }
    None
}

/// Detects `pack.mcmeta` at root or 1-level wrapper and classifies into ResourcePack vs DataPack.
pub fn detect_resource_or_datapack(
    zip: &mut LenientZipReader,
    entry_names: &[String],
    archive_stem: &str,
    meta: &mut ParsedBlobMetadata,
) -> Option<DetectedResourceKind> {
    let (nested_prefix, mcmeta_entry) = detect_pack_mcmeta(entry_names)?;
    let prefix_str = nested_prefix.as_deref().unwrap_or("");
    let has_assets = entry_names.iter().any(|e| {
        e.strip_prefix(prefix_str)
            .is_some_and(|r| r.starts_with("assets/"))
    });
    let has_data = entry_names.iter().any(|e| {
        e.strip_prefix(prefix_str)
            .is_some_and(|r| r.starts_with("data/"))
    });

    let icon_entry = format!("{prefix_str}pack.png");
    meta.icon_png_bytes = zip.read_entry_bytes(&icon_entry, MAX_ICON_READ_BYTES);
    meta.mod_name = Some(archive_stem.to_string());

    if let Some(raw) = zip.read_entry_string(&mcmeta_entry, 256 * 1024)
        && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
        && let Some(fmt) = val
            .get("pack")
            .and_then(|p| p.get("pack_format"))
            .and_then(|v| v.as_i64())
    {
        meta.mod_version = Some(format!("pack_format {fmt}"));
    }

    if has_data && !has_assets {
        meta.resource_type = "datapack".to_string();
        return Some(DetectedResourceKind::DataPack);
    }

    meta.resource_type = "resourcepack".to_string();
    Some(DetectedResourceKind::ResourcePack { nested_prefix })
}

pub fn detect_pack_mcmeta(entries: &[String]) -> Option<(Option<String>, String)> {
    if let Some(found) = entries
        .iter()
        .find(|e| e.eq_ignore_ascii_case("pack.mcmeta"))
    {
        return Some((None, found.clone()));
    }
    for e in entries {
        if let Some((first, rest)) = e.split_once('/')
            && !first.is_empty()
            && rest.eq_ignore_ascii_case("pack.mcmeta")
        {
            return Some((Some(format!("{first}/")), e.clone()));
        }
    }
    None
}
