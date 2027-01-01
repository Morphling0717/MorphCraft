use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use core_types::AppResult;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::cas::ParsedBlobMetadata;
use crate::parsers::icon_extractor::resolve_icon_bytes_from_zip;
use crate::parsers::jvm_class::{parse_class_mod_hints, read_class_major_version};
use crate::parsers::lenient_json::parse_lenient_json;
use crate::parsers::lenient_zip::LenientZipReader;
use crate::parsers::pack_detector::{
    detect_modpack_archive, detect_resource_or_datapack, detect_shaderpack_prefix,
};
use crate::world_peeler::{WorldArchivePeelPlan, analyze_nested_world_archive};

const MAX_MANIFEST_TEXT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
pub enum DetectedResourceKind {
    Mod,
    OptiFineInstaller {
        version_hint: Option<String>,
    },
    ResourcePack {
        nested_prefix: Option<String>,
    },
    ShaderPack {
        nested_prefix: Option<String>,
    },
    DataPack,
    WorldSave {
        peel_plan: WorldArchivePeelPlan,
    },
    Modpack {
        format_label: String,
        pack_name: String,
    },
    Unknown,
}

const SHADED_CLASS_PREFIXES: &[&str] = &[
    "com/google/",
    "org/apache/",
    "org/objectweb/",
    "io/netty/",
    "kotlin/",
    "kotlinx/",
    "scala/",
    "org/slf4j/",
    "org/json/",
    "javax/",
    "jakarta/",
    "META-INF/versions/",
];

/// Parses an archive (`.jar`, `.litemod`, `.zip`, `.mrpack`, or malformed `.jar.zip`/`.apk`)
/// into both its semantic `DetectedResourceKind` and full `ParsedBlobMetadata` for `cas_blobs`.
pub fn parse_archive_metadata(
    path: &Path,
    filename_hint: &str,
) -> AppResult<(DetectedResourceKind, ParsedBlobMetadata)> {
    let mut zip = LenientZipReader::open(path)?;
    let entry_names: Vec<String> = zip.entry_names().to_vec();
    let entry_refs: Vec<&str> = entry_names.iter().map(String::as_str).collect();

    // 1. Modpack detection (intercepts accidental drop into `mods/`!)
    if let Some(modpack_kind) = detect_modpack_archive(&mut zip, filename_hint) {
        let meta = ParsedBlobMetadata {
            resource_type: "modpack".to_string(),
            ..Default::default()
        };
        return Ok((modpack_kind, meta));
    }

    let archive_stem = Path::new(filename_hint)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("World");

    // 2. Mod manifests BEFORE WorldSave so Mods bundling template `level.dat` files
    // (e.g. Skyblock / structure-template mods) are NEVER misclassified as saves!
    let manifest_map = zip
        .read_entry_string("META-INF/MANIFEST.MF", 256 * 1024)
        .map(|raw| parse_jar_manifest(&raw))
        .unwrap_or_default();

    let mut meta = ParsedBlobMetadata::default();
    let mut loaders = BTreeSet::new();
    let mut provided = BTreeSet::new();
    let mut mixins = BTreeSet::new();
    let mut icon_candidate_path: Option<String> = None;
    let mut detected_as_mod = false;
    let is_optifine_installer_jar =
        zip.has_entry("optifine/Patcher.class") || zip.has_entry("optifine/Installer.class");

    // 3a. Fabric (`fabric.mod.json`)
    if let Some(raw) = zip.read_entry_string("fabric.mod.json", MAX_MANIFEST_TEXT_BYTES)
        && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
    {
        detected_as_mod = true;
        loaders.insert("fabric".to_string());
        if let Some(id) = val.get("id").and_then(|v| v.as_str()).map(str::trim)
            && !id.is_empty()
        {
            meta.mod_id = Some(id.to_string());
        }
        if let Some(name) = val.get("name").and_then(|v| v.as_str()).map(str::trim)
            && !name.is_empty()
        {
            meta.mod_name = Some(name.to_string());
        }
        if let Some(ver) = val.get("version").and_then(|v| v.as_str()).map(str::trim)
            && !ver.is_empty()
        {
            meta.mod_version = Some(ver.to_string());
        }
        if let Some(arr) = val.get("provides").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    provided.insert(s.to_string());
                }
            }
        }
        if let Some(arr) = val.get("mixins").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    mixins.insert(s.to_string());
                } else if let Some(s) = item.get("config").and_then(|c| c.as_str()) {
                    mixins.insert(s.to_string());
                }
            }
        }
        if let Some(icon) = val.get("icon") {
            if let Some(s) = icon.as_str() {
                icon_candidate_path = Some(s.to_string());
            } else if let Some(obj) = icon.as_object() {
                icon_candidate_path = obj
                    .iter()
                    .max_by_key(|(k, _)| k.parse::<u32>().unwrap_or(0))
                    .and_then(|(_, v)| v.as_str())
                    .map(ToString::to_string);
            }
        }
    }

    // 3b. Quilt (`quilt.mod.json`)
    if let Some(raw) = zip.read_entry_string("quilt.mod.json", MAX_MANIFEST_TEXT_BYTES)
        && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
    {
        detected_as_mod = true;
        loaders.insert("quilt".to_string());
        if let Some(ql) = val.get("quilt_loader") {
            if meta.mod_id.is_none()
                && let Some(id) = ql.get("id").and_then(|v| v.as_str())
            {
                meta.mod_id = Some(id.to_string());
            }
            if meta.mod_version.is_none()
                && let Some(ver) = ql.get("version").and_then(|v| v.as_str())
            {
                meta.mod_version = Some(ver.to_string());
            }
            if meta.mod_name.is_none()
                && let Some(name) = ql
                    .get("metadata")
                    .and_then(|m| m.get("name"))
                    .and_then(|v| v.as_str())
            {
                meta.mod_name = Some(name.to_string());
            }
            if icon_candidate_path.is_none()
                && let Some(icon) = ql
                    .get("metadata")
                    .and_then(|m| m.get("icon"))
                    .and_then(|v| v.as_str())
            {
                icon_candidate_path = Some(icon.to_string());
            }
        }
        if let Some(m) = val.get("mixin") {
            if let Some(s) = m.as_str() {
                mixins.insert(s.to_string());
            } else if let Some(arr) = m.as_array() {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        mixins.insert(s.to_string());
                    }
                }
            }
        }
    }

    // 3c. NeoForge (`META-INF/neoforge.mods.toml`) & Forge (`META-INF/mods.toml`)
    for (toml_path, loader_tag) in [
        ("META-INF/neoforge.mods.toml", "neoforge"),
        ("META-INF/mods.toml", "forge"),
    ] {
        if let Some(raw) = zip.read_entry_string(toml_path, MAX_MANIFEST_TEXT_BYTES)
            && let Ok(doc) = toml::from_str::<toml::Value>(&raw)
        {
            detected_as_mod = true;
            loaders.insert(loader_tag.to_string());
            let impl_ver = manifest_map
                .get("implementation-version")
                .map(String::as_str)
                .unwrap_or("");

            // Forge & NeoForge allow `logoFile = "..."` at the root of `mods.toml`!
            if icon_candidate_path.is_none()
                && let Some(root_logo) = doc
                    .get("logoFile")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                icon_candidate_path = Some(root_logo.to_string());
            }

            if let Some(mods_arr) = doc.get("mods").and_then(|v| v.as_array()) {
                for (idx, m) in mods_arr.iter().enumerate() {
                    let mod_id = m.get("modId").and_then(|v| v.as_str()).map(str::trim);
                    let disp = m.get("displayName").and_then(|v| v.as_str()).map(str::trim);
                    let raw_ver = m.get("version").and_then(|v| v.as_str()).map(str::trim);
                    let expanded_ver = raw_ver.map(|v| {
                        if !impl_ver.is_empty() {
                            v.replace("${file.jarVersion}", impl_ver)
                        } else {
                            v.to_string()
                        }
                    });
                    if idx == 0 {
                        if meta.mod_id.is_none()
                            && let Some(id) = mod_id
                        {
                            meta.mod_id = Some(id.to_string());
                        }
                        if meta.mod_name.is_none()
                            && let Some(d) = disp
                        {
                            meta.mod_name = Some(d.to_string());
                        }
                        if meta.mod_version.is_none()
                            && let Some(v) = expanded_ver
                        {
                            meta.mod_version = Some(v);
                        }
                        if icon_candidate_path.is_none()
                            && let Some(logo) = m
                                .get("logoFile")
                                .and_then(|v| v.as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        {
                            icon_candidate_path = Some(logo.to_string());
                        }
                    } else if let Some(id) = mod_id {
                        provided.insert(id.to_string());
                    }
                }
            }

            if let Some(mixins_arr) = doc.get("mixins").and_then(|v| v.as_array()) {
                for item in mixins_arr {
                    if let Some(cfg) = item.get("config").and_then(|v| v.as_str()) {
                        mixins.insert(cfg.to_string());
                    }
                }
            }
        }
    }

    // Extract JarJar nested sub-mod IDs (`META-INF/jarjar/metadata.json`)
    if let Some(raw) = zip.read_entry_string("META-INF/jarjar/metadata.json", 512 * 1024)
        && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
        && let Some(jars) = val.get("jars").and_then(|v| v.as_array())
    {
        for j in jars {
            if let Some(art) = j
                .get("identifier")
                .and_then(|id| id.get("artifact"))
                .and_then(|a| a.as_str())
            {
                provided.insert(art.to_string());
            }
        }
    }

    // 3d. Legacy Forge `mcmod.info`
    if !detected_as_mod
        && let Some(raw) = zip.read_entry_string("mcmod.info", MAX_MANIFEST_TEXT_BYTES)
        && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
    {
        let first_mod = if let Some(arr) = val.as_array() {
            arr.first()
        } else {
            val.get("modList")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
        };
        if let Some(m) = first_mod {
            detected_as_mod = true;
            loaders.insert("forge".to_string());
            meta.mod_id = m
                .get("modid")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string());
            meta.mod_name = m
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string());
            meta.mod_version = m
                .get("version")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string());
            if let Some(logo) = m
                .get("logoFile")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                icon_candidate_path = Some(logo.to_string());
            }
        }
    }

    // 3e. LiteLoader (`litemod.json`)
    if !detected_as_mod
        && let Some(raw) = zip.read_entry_string("litemod.json", MAX_MANIFEST_TEXT_BYTES)
        && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
    {
        detected_as_mod = true;
        loaders.insert("liteloader".to_string());
        meta.mod_name = val
            .get("name")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        meta.mod_id = meta.mod_name.as_ref().map(|n| n.to_ascii_lowercase());
        meta.mod_version = val
            .get("version")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
    }

    // 3f. OptiFine Config.class direct O(1) probe
    for of_cls in [
        "Config.class",
        "net/optifine/Config.class",
        "notch/net/optifine/Config.class",
    ] {
        if let Some(cls_bytes) = zip.read_entry_bytes(of_cls, 512 * 1024)
            && let Some(hints) = parse_class_mod_hints(&cls_bytes)
            && let (Some(mc), Some(ed), Some(rel)) = (
                hints.optifine_mc_version,
                hints.optifine_edition,
                hints.optifine_release,
            )
        {
            detected_as_mod = true;
            loaders.insert("optifine".to_string());
            meta.mod_id = Some("optifine".to_string());
            meta.mod_name = Some("OptiFine".to_string());
            meta.mod_version = Some(format!("{mc}_{ed}_{rel}"));
            meta.max_class_major = Some(hints.major_version);
            break;
        }
    }

    // 3g. Collect `*.mixins.json` filenames & MANIFEST `MixinConfigs` for fast crash attribution
    if let Some(mc_attr) = manifest_map.get("mixinconfigs") {
        for part in mc_attr.split(',') {
            let p = part.trim();
            if !p.is_empty() {
                mixins.insert(p.to_string());
            }
        }
    }
    for name in &entry_names {
        if !name.contains('/') && name.ends_with(".mixins.json") {
            mixins.insert(name.clone());
        }
    }

    // 3h. Fast 8-byte `.class` major version sampling + LAZY `@Mod` fallback ONLY when needed
    let needs_lazy_class_fallback = !detected_as_mod
        || meta.mod_id.is_none()
        || meta
            .mod_version
            .as_deref()
            .is_some_and(|v| v.contains("${") || v.contains("@VERSION@"));

    let class_entries: Vec<&String> = entry_names
        .iter()
        .filter(|n| n.ends_with(".class") && !n.contains('$'))
        .collect();

    if !class_entries.is_empty() {
        let mut max_major = meta.max_class_major.unwrap_or(0);
        for cls_name in class_entries.iter().take(24) {
            if let Some(hdr) = zip.read_entry_bytes(cls_name, 8)
                && let Some(maj) = read_class_major_version(&hdr)
            {
                max_major = max_major.max(maj);
            }
        }
        if max_major > 0 {
            meta.max_class_major = Some(max_major);
        }

        if needs_lazy_class_fallback {
            let mut saw_forge_pkg = false;
            let candidate_classes = class_entries.iter().filter(|name| {
                !SHADED_CLASS_PREFIXES
                    .iter()
                    .any(|pref| name.starts_with(pref))
            });
            for cls_name in candidate_classes.take(64) {
                if let Some(cls_bytes) = zip.read_entry_bytes(cls_name, 256 * 1024)
                    && let Some(hints) = parse_class_mod_hints(&cls_bytes)
                {
                    if hints.used_forge_package {
                        saw_forge_pkg = true;
                    }
                    if let Some(id) = hints.mod_id {
                        detected_as_mod = true;
                        loaders.insert("forge".to_string());
                        if meta.mod_id.is_none() {
                            meta.mod_id = Some(id);
                        }
                        if meta.mod_name.is_none() {
                            meta.mod_name = hints.mod_name;
                        }
                        if meta.mod_version.is_none()
                            || meta
                                .mod_version
                                .as_deref()
                                .is_some_and(|v| v.contains("${") || v.contains("@VERSION@"))
                        {
                            meta.mod_version = hints.mod_version;
                        }
                        break;
                    }
                }
            }
            if !detected_as_mod
                && (saw_forge_pkg
                    || manifest_map.contains_key("fmlcoreplugin")
                    || manifest_map.contains_key("tweakclass"))
            {
                detected_as_mod = true;
                loaders.insert("forge".to_string());
                if meta.mod_id.is_none() {
                    meta.mod_id = Some(archive_stem.to_ascii_lowercase());
                }
            }
        }
    }

    if is_optifine_installer_jar
        && !loaders.contains("fabric")
        && !loaders.contains("quilt")
        && !loaders.contains("neoforge")
    {
        meta.resource_type = "installer".to_string();
        meta.mod_id = Some("optifine".to_string());
        meta.mod_name = Some("OptiFine Installer".to_string());
        return Ok((
            DetectedResourceKind::OptiFineInstaller {
                version_hint: meta.mod_version.clone(),
            },
            meta,
        ));
    }

    if detected_as_mod {
        meta.resource_type = "mod".to_string();
        meta.loader_flags = loaders.into_iter().collect();
        meta.provided_mod_ids = provided.into_iter().collect();
        meta.mixin_configs = mixins.into_iter().collect();
        if meta.mod_name.is_none() {
            meta.mod_name = meta
                .mod_id
                .clone()
                .or_else(|| Some(archive_stem.to_string()));
        }
        meta.icon_png_bytes = resolve_icon_bytes_from_zip(
            &mut zip,
            icon_candidate_path.as_deref(),
            meta.mod_id.as_deref(),
        );
        return Ok((DetectedResourceKind::Mod, meta));
    }

    // 3. World Save detection (`depth <= 4` containing `level.dat`) — after Mod manifests
    if let Some(peel_plan) = analyze_nested_world_archive(archive_stem, &entry_refs) {
        let world_meta = ParsedBlobMetadata {
            resource_type: "save".to_string(),
            mod_name: Some(peel_plan.suggested_world_folder_name.clone()),
            ..Default::default()
        };
        return Ok((DetectedResourceKind::WorldSave { peel_plan }, world_meta));
    }

    // 4. ShaderPack detection
    if let Some(nested_prefix) = detect_shaderpack_prefix(&entry_names) {
        meta.resource_type = "shaderpack".to_string();
        meta.mod_name = Some(archive_stem.to_string());
        meta.icon_png_bytes = resolve_icon_bytes_from_zip(&mut zip, None, None);
        return Ok((DetectedResourceKind::ShaderPack { nested_prefix }, meta));
    }

    // 5. ResourcePack vs DataPack (`pack.mcmeta`)
    if let Some(pack_kind) =
        detect_resource_or_datapack(&mut zip, &entry_names, archive_stem, &mut meta)
    {
        return Ok((pack_kind, meta));
    }

    meta.resource_type = "unknown".to_string();
    meta.mod_name = Some(archive_stem.to_string());
    Ok((DetectedResourceKind::Unknown, meta))
}

/// Parses `META-INF/MANIFEST.MF` obeying Oracle's 72-byte continuation line rule:
/// any line starting with a single ASCII space `' '` is concatenated directly onto the previous line.
pub fn parse_jar_manifest(raw: &str) -> HashMap<String, String> {
    let mut logical_lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        let clean = line.trim_end_matches('\r');
        if let Some(cont) = clean.strip_prefix(' ') {
            if let Some(prev) = logical_lines.last_mut() {
                prev.push_str(cont);
            }
        } else if !clean.is_empty() {
            logical_lines.push(clean.to_string());
        }
    }

    let mut map = HashMap::new();
    for line in logical_lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if !key.is_empty() && !val.is_empty() {
                map.insert(key, val);
            }
        }
    }
    map
}
