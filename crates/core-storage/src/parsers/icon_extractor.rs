use std::path::Path;

use crate::cas::detect_raster_icon_mime;
use crate::parsers::lenient_json::parse_lenient_json;
use crate::parsers::lenient_zip::LenientZipReader;

const MAX_ICON_READ_BYTES: usize = 2 * 1024 * 1024;

const EXCLUDED_TEXTURE_SEGMENTS: &[&str] = &[
    "/textures/block/",
    "/textures/blocks/",
    "/textures/item/",
    "/textures/items/",
    "/textures/entity/",
    "/textures/gui/",
    "/textures/models/",
    "/textures/particle/",
    "/textures/environment/",
    "/textures/font/",
    "/textures/painting/",
    "/textures/colormap/",
];

const RASTER_EXTS: &[&str] = &[".png", ".webp", ".gif", ".jpg", ".jpeg"];

/// Normalizes a manifest-declared `logoFile` / `icon` path into safe ZIP-root relative candidates.
/// Handles leading `/`, `./`, backslashes, and `../` prefixes authored relative to `META-INF/`.
pub fn normalize_manifest_icon_candidates(raw: &str) -> Vec<String> {
    let trimmed = raw.trim().replace('\\', "/");
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut stripped = trimmed.as_str();
    loop {
        if let Some(rest) = stripped.strip_prefix('/') {
            stripped = rest;
        } else if let Some(rest) = stripped.strip_prefix("./") {
            stripped = rest;
        } else if let Some(rest) = stripped.strip_prefix("../") {
            stripped = rest;
        } else {
            break;
        }
    }

    if stripped.is_empty()
        || stripped
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Vec::new();
    }

    let mut out = vec![stripped.to_string()];
    let meta_rel = format!("META-INF/{stripped}");
    out.push(meta_rel);
    out
}

fn try_read_valid_raster(zip: &mut LenientZipReader, entry_name: &str) -> Option<Vec<u8>> {
    let bytes = zip.read_entry_bytes(entry_name, MAX_ICON_READ_BYTES)?;
    detect_raster_icon_mime(&bytes)?;
    Some(bytes)
}

/// Resolves raster icon bytes (`PNG`, `JPEG`, `GIF`, `WebP`) from an open archive:
/// 1. Manifest-declared `logoFile` / `icon` (including `META-INF/` relative `../` paths);
/// 2. Standard root & `assets/<mod_id>/` convention filenames (`icon`, `logo`, `pack`, `banner`);
/// 3. Shallow (`depth <= 2`) non-texture raster files whose filename contains `icon`/`logo`/`banner`.
pub fn resolve_icon_bytes_from_zip(
    zip: &mut LenientZipReader,
    declared_icon: Option<&str>,
    mod_id: Option<&str>,
) -> Option<Vec<u8>> {
    if let Some(raw_decl) = declared_icon {
        for cand in normalize_manifest_icon_candidates(raw_decl) {
            if let Some(bytes) = try_read_valid_raster(zip, &cand) {
                return Some(bytes);
            }
        }
    }

    let clean_mid = mod_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());

    let mut exact_probes: Vec<String> = Vec::with_capacity(24);
    for stem in ["icon", "logo", "mod_logo", "modicon", "pack", "banner"] {
        for ext in RASTER_EXTS {
            exact_probes.push(format!("{stem}{ext}"));
        }
    }
    if let Some(mid) = &clean_mid {
        for ext in RASTER_EXTS {
            exact_probes.push(format!("{mid}{ext}"));
            exact_probes.push(format!("{mid}_icon{ext}"));
            exact_probes.push(format!("{mid}_logo{ext}"));
            exact_probes.push(format!("assets/{mid}/icon{ext}"));
            exact_probes.push(format!("assets/{mid}/logo{ext}"));
            exact_probes.push(format!("assets/{mid}/{mid}{ext}"));
            exact_probes.push(format!("assets/{mid}/banner{ext}"));
        }
    }

    for probe in &exact_probes {
        if zip.has_entry(probe)
            && let Some(bytes) = try_read_valid_raster(zip, probe)
        {
            return Some(bytes);
        }
    }

    // Shallow keyword fallback (never touches gameplay item/block/gui texture folders!)
    let entries: Vec<String> = zip.entry_names().to_vec();
    let mut keyword_hits: Vec<String> = Vec::new();
    for entry in entries {
        let lower = entry.to_ascii_lowercase();
        if !RASTER_EXTS.iter().any(|ext| lower.ends_with(ext)) {
            continue;
        }
        let slash_count = lower.matches('/').count();
        if slash_count > 2 {
            continue;
        }
        let wrapped = format!("/{lower}");
        if EXCLUDED_TEXTURE_SEGMENTS
            .iter()
            .any(|seg| wrapped.contains(seg))
        {
            continue;
        }
        let file_part = lower.rsplit('/').next().unwrap_or(&lower);
        let is_root_single = slash_count == 0 && !lower.starts_with("meta-inf");
        let has_logo_word = file_part.contains("icon")
            || file_part.contains("logo")
            || file_part.contains("banner")
            || file_part == "proxypack.png";
        if has_logo_word || is_root_single {
            keyword_hits.push(entry);
        }
    }

    // Prefer entries with explicit `icon`/`logo`/`banner` keyword over generic root PNGs
    keyword_hits.sort_by_key(|e| {
        let l = e.to_ascii_lowercase();
        let fname = l.rsplit('/').next().unwrap_or(&l);
        let explicit = fname.contains("icon") || fname.contains("logo") || fname.contains("banner");
        (!explicit, l.matches('/').count(), l.len())
    });

    for hit in keyword_hits.into_iter().take(4) {
        if let Some(bytes) = try_read_valid_raster(zip, &hit) {
            return Some(bytes);
        }
    }

    None
}

/// Re-scans an existing local CAS archive on disk to extract any embedded raster icon
/// in a SINGLE `LenientZipReader` open without scanning `.class` constant pools.
pub fn extract_archive_icon_bytes(path: &Path, mod_id_hint: Option<&str>) -> Option<Vec<u8>> {
    const MANIFEST_CAP: usize = 512 * 1024;
    let mut zip = LenientZipReader::open(path).ok()?;
    let mut declared_icon: Option<String> = None;
    let mut discovered_mod_id: Option<String> = mod_id_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    if let Some(raw) = zip.read_entry_string("fabric.mod.json", MANIFEST_CAP)
        && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
    {
        if discovered_mod_id.is_none()
            && let Some(id) = val.get("id").and_then(|v| v.as_str()).map(str::trim)
            && !id.is_empty()
        {
            discovered_mod_id = Some(id.to_string());
        }
        if let Some(icon) = val.get("icon") {
            if let Some(s) = icon.as_str() {
                declared_icon = Some(s.to_string());
            } else if let Some(obj) = icon.as_object() {
                declared_icon = obj
                    .iter()
                    .max_by_key(|(k, _)| k.parse::<u32>().unwrap_or(0))
                    .and_then(|(_, v)| v.as_str())
                    .map(ToString::to_string);
            }
        }
    }

    if declared_icon.is_none()
        && let Some(raw) = zip.read_entry_string("quilt.mod.json", MANIFEST_CAP)
        && let Ok(val) = parse_lenient_json::<serde_json::Value>(&raw)
        && let Some(ql) = val.get("quilt_loader")
    {
        if discovered_mod_id.is_none()
            && let Some(id) = ql.get("id").and_then(|v| v.as_str())
        {
            discovered_mod_id = Some(id.to_string());
        }
        if let Some(icon) = ql
            .get("metadata")
            .and_then(|m| m.get("icon"))
            .and_then(|v| v.as_str())
        {
            declared_icon = Some(icon.to_string());
        }
    }

    if declared_icon.is_none() {
        for toml_path in ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"] {
            if let Some(raw) = zip.read_entry_string(toml_path, MANIFEST_CAP)
                && let Ok(doc) = toml::from_str::<toml::Value>(&raw)
            {
                if let Some(root_logo) = doc
                    .get("logoFile")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    declared_icon = Some(root_logo.to_string());
                }
                if let Some(first_mod) = doc
                    .get("mods")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                {
                    if discovered_mod_id.is_none()
                        && let Some(id) = first_mod
                            .get("modId")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                        && !id.is_empty()
                    {
                        discovered_mod_id = Some(id.to_string());
                    }
                    if declared_icon.is_none()
                        && let Some(logo) = first_mod
                            .get("logoFile")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    {
                        declared_icon = Some(logo.to_string());
                    }
                }
                if declared_icon.is_some() {
                    break;
                }
            }
        }
    }

    if declared_icon.is_none()
        && let Some(raw) = zip.read_entry_string("mcmod.info", MANIFEST_CAP)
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
            if discovered_mod_id.is_none()
                && let Some(id) = m.get("modid").and_then(|v| v.as_str()).map(str::trim)
                && !id.is_empty()
            {
                discovered_mod_id = Some(id.to_string());
            }
            if let Some(logo) = m
                .get("logoFile")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                declared_icon = Some(logo.to_string());
            }
        }
    }

    resolve_icon_bytes_from_zip(
        &mut zip,
        declared_icon.as_deref(),
        discovered_mod_id.as_deref(),
    )
}

const PNG_MAGIC_8: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

fn parse_png_square_dim(bytes: &[u8]) -> Option<u32> {
    if bytes.len() < 24 || !bytes.starts_with(PNG_MAGIC_8) || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    (w == h && (16..=256).contains(&w)).then_some(w)
}

/// Stage-4B post-remote fallback: ONLY invoked after remote Modrinth/CurseForge/MCMOD lookups
/// confirm an archive (such as a modpack author's private custom mod) has no published project
/// logo anywhere online. Extracts the cleanest `1:1` square (`16..=256px`) pixel item/skill/block
/// PNG from inside the archive while strictly filtering out armor layers, emissive masks, GUI bars,
/// particles, and fonts.
pub fn extract_representative_item_sprite_bytes(
    path: &Path,
    mod_id_hint: Option<&str>,
) -> Option<Vec<u8>> {
    let mut zip = LenientZipReader::open(path).ok()?;
    let clean_mid = mod_id_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());

    const SKIP_SUBSTRS: &[&str] = &[
        "/armor/",
        "/models/",
        "/font/",
        "/colormap/",
        "/particle/",
        "/particles/",
        "/environment/",
        "/effect/",
        "/effeks/",
        "/sky/",
        "/shadow/",
        "/lightmap/",
        "/entity/",
        "/painting/",
        "/misc/",
        "/mob_effect/",
        "_e.png",
        "_emissive.png",
        "_n.png",
        "_s.png",
        "_overlay.png",
        "_glow.png",
        "_mask.png",
        "boss_bar",
        "widgets",
        "container",
        "background",
        "gradient",
    ];

    let entries: Vec<String> = zip.entry_names().to_vec();
    let mut scored: Vec<(u8, usize, String)> = Vec::new();
    for entry in entries {
        let lower = entry.to_ascii_lowercase();
        if !lower.ends_with(".png") || !lower.starts_with("assets/") {
            continue;
        }
        if SKIP_SUBSTRS.iter().any(|s| lower.contains(s)) {
            continue;
        }

        let in_mod_ns = clean_mid
            .as_deref()
            .is_some_and(|mid| lower.starts_with(&format!("assets/{mid}/")));
        let in_vanilla_ns = lower.starts_with("assets/minecraft/");

        let tier: Option<u8> = if lower.contains("/textures/item/")
            || lower.contains("/textures/items/")
        {
            Some(if in_mod_ns {
                0
            } else if !in_vanilla_ns {
                3
            } else {
                6
            })
        } else if lower.contains("/textures/gui/skills/") || lower.contains("/textures/gui/icon") {
            Some(if in_mod_ns { 1 } else { 4 })
        } else if lower.contains("/textures/block/") || lower.contains("/textures/blocks/") {
            Some(if in_mod_ns {
                2
            } else if !in_vanilla_ns {
                5
            } else {
                7
            })
        } else {
            None
        };

        if let Some(t) = tier {
            scored.push((t, lower.len(), entry));
        }
    }

    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut fallback_small: Option<Vec<u8>> = None;
    for (_, _, name) in scored.into_iter().take(40) {
        let Some(bytes) = zip.read_entry_bytes(&name, MAX_ICON_READ_BYTES) else {
            continue;
        };
        if parse_png_square_dim(&bytes).is_none() {
            continue;
        }
        if bytes.len() >= 180 {
            return Some(bytes);
        }
        if fallback_small.is_none() {
            fallback_small = Some(bytes);
        }
    }

    fallback_small
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use tempfile::NamedTempFile;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;
    use crate::parse_archive_metadata;

    const TINY_PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
    ];
    const TINY_GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";

    #[test]
    fn extracts_root_toml_logo_relative_parent_path_gif_and_ignores_item_textures() {
        // 1. Root-level `logoFile` in `META-INF/mods.toml` (e.g. Botania, Bookshelf)
        let f1 = NamedTempFile::new().unwrap();
        {
            let mut zw = ZipWriter::new(f1.reopen().unwrap());
            let opts = SimpleFileOptions::default();
            zw.start_file("META-INF/mods.toml", opts).unwrap();
            zw.write_all(
                br#"
modLoader="javafml"
loaderVersion="[47,)"
license="MIT"
logoFile="logo.png"
[[mods]]
modId="botania"
version="1.20.1-446"
displayName="Botania"
"#,
            )
            .unwrap();
            zw.start_file("logo.png", opts).unwrap();
            zw.write_all(TINY_PNG).unwrap();
            zw.finish().unwrap();
        }
        let (_, meta1) = parse_archive_metadata(f1.path(), "Botania.jar").unwrap();
        assert_eq!(meta1.icon_png_bytes.as_deref(), Some(TINY_PNG));

        // 2. `../assets/...` relative path + GIF format + no fallback onto `/textures/item/`
        let f2 = NamedTempFile::new().unwrap();
        {
            let mut zw = ZipWriter::new(f2.reopen().unwrap());
            let opts = SimpleFileOptions::default();
            zw.start_file("META-INF/mods.toml", opts).unwrap();
            zw.write_all(
                br#"
modLoader="javafml"
loaderVersion="[47,)"
license="MIT"
[[mods]]
modId="simplyswords"
logoFile="../assets/simplyswords/SimplyLogo.gif"
"#,
            )
            .unwrap();
            zw.start_file("assets/simplyswords/SimplyLogo.gif", opts)
                .unwrap();
            zw.write_all(TINY_GIF).unwrap();
            zw.finish().unwrap();
        }
        let (_, meta2) = parse_archive_metadata(f2.path(), "SimplySwords.jar").unwrap();
        assert_eq!(meta2.icon_png_bytes.as_deref(), Some(TINY_GIF));

        // 3. Jar with ONLY `assets/apotheosis/textures/item/gem.png` and no logo MUST return None
        // (so Tier-2 platform icon backfill fetches the real project logo instead of a random item!)
        let f3 = NamedTempFile::new().unwrap();
        {
            let mut zw = ZipWriter::new(f3.reopen().unwrap());
            let opts = SimpleFileOptions::default();
            zw.start_file("META-INF/mods.toml", opts).unwrap();
            zw.write_all(
                br#"
modLoader="javafml"
loaderVersion="[47,)"
license="MIT"
[[mods]]
modId="apotheosis"
"#,
            )
            .unwrap();
            zw.start_file("assets/apotheosis/textures/item/gem_icon.png", opts)
                .unwrap();
            zw.write_all(TINY_PNG).unwrap();
            zw.finish().unwrap();
        }
        let (_, meta3) = parse_archive_metadata(f3.path(), "Apotheosis.jar").unwrap();
        assert!(meta3.icon_png_bytes.is_none());
    }

    fn synthetic_png(w: u32, h: u32, extra_payload_len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(32 + extra_payload_len);
        out.extend_from_slice(PNG_MAGIC_8);
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(b"IHDR");
        out.extend_from_slice(&w.to_be_bytes());
        out.extend_from_slice(&h.to_be_bytes());
        out.extend_from_slice(&[8, 6, 0, 0, 0]);
        out.resize(32 + extra_payload_len, 0xAB);
        out
    }

    #[test]
    fn representative_sprite_picks_square_item_over_boss_bar_and_emissive_masks() {
        let f = NamedTempFile::new().unwrap();
        let boss_bar = synthetic_png(182, 5, 220);
        let armor = synthetic_png(64, 32, 220);
        let emissive = synthetic_png(16, 16, 220);
        let item_sword = synthetic_png(16, 16, 240);

        {
            let mut zw = ZipWriter::new(f.reopen().unwrap());
            let opts = SimpleFileOptions::default();
            zw.start_file("assets/duelcraft/textures/gui/boss_bar.png", opts)
                .unwrap();
            zw.write_all(&boss_bar).unwrap();
            zw.start_file("assets/duelcraft/textures/armor/knight_1.png", opts)
                .unwrap();
            zw.write_all(&armor).unwrap();
            zw.start_file("assets/duelcraft/textures/item/blade_e.png", opts)
                .unwrap();
            zw.write_all(&emissive).unwrap();
            zw.start_file("assets/duelcraft/textures/item/relic_sword.png", opts)
                .unwrap();
            zw.write_all(&item_sword).unwrap();
            zw.finish().unwrap();
        }

        let got = extract_representative_item_sprite_bytes(f.path(), Some("duelcraft"));
        assert_eq!(got.as_deref(), Some(item_sword.as_slice()));
    }
}
