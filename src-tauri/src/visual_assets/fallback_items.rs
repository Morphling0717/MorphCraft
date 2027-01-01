use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use core_net::{MirrorPreference, NetClient};
use core_types::{ResolvedAppPaths, SafeJsUint};
use flate2::read::DeflateDecoder;
use reqwest::StatusCode;
use reqwest::header::RANGE;
use tracing::debug;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::bootstrap::range_zip::crc32_ieee;
use super::bootstrap::{
    V1214_BMCLAPI_CLIENT_URL, V1214_OFFICIAL_CLIENT_URL, clear_readonly_if_exists,
    prune_stale_visual_cache_files,
};
use super::{McBlockTextureDto, PNG_MAGIC, VisualAssetCache};

/// Official Mojang `16x16` item sprites & `64x64` entity chest sheet extracted at runtime from
/// local client `.jar`s (or tiny verified Range slices of official `1.21.4.jar` on blank PCs).
/// Zero Mojang bytes are stored in Git.
pub const CANONICAL_FALLBACK_ITEMS: &[(&str, &[&str])] = &[
    (
        "enchanted_book",
        &["item/enchanted_book", "items/enchanted_book"],
    ),
    ("painting", &["item/painting", "items/painting"]),
    ("ender_eye", &["item/ender_eye", "items/ender_eye"]),
    ("filled_map", &["item/filled_map", "items/map_filled"]),
    ("clock_00", &["item/clock_00", "items/clock_00"]),
    ("compass_16", &["item/compass_16", "items/compass_16"]),
    ("ender_pearl", &["item/ender_pearl", "items/ender_pearl"]),
    ("comparator", &["item/comparator", "items/comparator"]),
    ("redstone", &["item/redstone", "items/redstone_dust"]),
    (
        "knowledge_book",
        &["item/knowledge_book", "items/knowledge_book"],
    ),
    ("bundle", &["item/bundle", "items/bundle"]),
    ("hopper", &["item/hopper", "items/hopper"]),
    ("emerald", &["item/emerald", "items/emerald"]),
    (
        "writable_book",
        &["item/writable_book", "items/book_writable"],
    ),
    ("spyglass", &["item/spyglass", "items/spyglass"]),
    ("iron_pickaxe", &["item/iron_pickaxe", "items/iron_pickaxe"]),
    ("barrier", &["item/barrier", "items/barrier"]),
    ("name_tag", &["item/name_tag", "items/name_tag"]),
    (
        "lapis_lazuli",
        &["item/lapis_lazuli", "items/dye_powder_blue"],
    ),
    ("book", &["item/book", "items/book_normal"]),
    (
        "flint_and_steel",
        &["item/flint_and_steel", "items/flint_and_steel"],
    ),
    ("armor_stand", &["item/armor_stand", "items/armor_stand"]),
    ("diamond", &["item/diamond", "items/diamond"]),
    ("cauldron", &["item/cauldron", "items/cauldron"]),
    (
        "experience_bottle",
        &["item/experience_bottle", "items/experience_bottle"],
    ),
    ("repeater", &["item/repeater", "items/repeater"]),
    ("lava_bucket", &["item/lava_bucket", "items/bucket_lava"]),
    ("unknown_server", &["misc/unknown_server"]),
    ("chest_normal", &["entity/chest/normal"]),
    (
        "enchanting_table_top",
        &["block/enchanting_table_top", "blocks/enchanting_table_top"],
    ),
    (
        "enchanting_table_side",
        &[
            "block/enchanting_table_side",
            "blocks/enchanting_table_side",
        ],
    ),
    (
        "enchanting_table_bottom",
        &[
            "block/enchanting_table_bottom",
            "blocks/enchanting_table_bottom",
        ],
    ),
    ("bookshelf", &["block/bookshelf", "blocks/bookshelf"]),
    ("netherrack", &["block/netherrack", "blocks/netherrack"]),
    ("copper_bulb", &["block/copper_bulb"]),
    ("copper_bulb_lit", &["block/copper_bulb_lit"]),
    (
        "redstone_torch",
        &["block/redstone_torch", "blocks/redstone_torch_on"],
    ),
    (
        "redstone_torch_off",
        &["block/redstone_torch_off", "blocks/redstone_torch_off"],
    ),
    ("server_ping_1", &["gui/sprites/server_list/ping_1"]),
    ("server_ping_2", &["gui/sprites/server_list/ping_2"]),
    ("server_ping_3", &["gui/sprites/server_list/ping_3"]),
    ("server_ping_4", &["gui/sprites/server_list/ping_4"]),
    ("server_ping_5", &["gui/sprites/server_list/ping_5"]),
    ("server_pinging_1", &["gui/sprites/server_list/pinging_1"]),
    ("server_pinging_2", &["gui/sprites/server_list/pinging_2"]),
    ("server_pinging_3", &["gui/sprites/server_list/pinging_3"]),
    ("server_pinging_4", &["gui/sprites/server_list/pinging_4"]),
    ("server_pinging_5", &["gui/sprites/server_list/pinging_5"]),
    (
        "server_unreachable",
        &["gui/sprites/server_list/unreachable"],
    ),
    ("server_join", &["gui/sprites/server_list/join"]),
    (
        "server_join_highlighted",
        &["gui/sprites/server_list/join_highlighted"],
    ),
];

pub(super) const SEALED_ITEMS_BUNDLE_FILENAME: &str = "official_items_v6.dat";
const MAX_ITEM_ENTRY_BYTES: u64 = 64 * 1024;
const MAX_UI_RANGE_SLICE_BYTES: usize = 512 * 1024;

// Verified byte ranges in official Mojang `1.21.4.jar` (SHA-1 a7e5a6024bfd3cd614625aa05629adf760020304):
const V1214_ITEMS_CD_RANGE: (u64, u64) = (26_309_400, 26_371_699);
const V1214_ITEMS_DATA_RANGE: (u64, u64) = (7_079_500, 7_355_200);
const V1214_CHEST_CD_RANGE: (u64, u64) = (26_523_522, 26_523_616);
const V1214_CHEST_DATA_RANGE: (u64, u64) = (8_097_285, 8_098_300);
const V1214_ENCHANT_BLOCKS_CD_RANGE: (u64, u64) = (26_425_350, 26_512_200);
const V1214_ENCHANT_BLOCKS_DATA_RANGE: (u64, u64) = (7_702_750, 8_032_650);
const V1214_SERVER_LIST_CD_RANGE: (u64, u64) = (26_622_350, 26_624_400);
const V1214_SERVER_LIST_DATA_RANGE: (u64, u64) = (9_346_150, 9_350_550);

pub fn sealed_fallback_items_path(paths: &ResolvedAppPaths) -> PathBuf {
    paths
        .store_dir
        .join("caches")
        .join("basecamp_visuals_v1")
        .join(SEALED_ITEMS_BUNDLE_FILENAME)
}

fn canonical_entry_path(id: &str) -> String {
    if id == "chest_normal" {
        "assets/minecraft/textures/entity/chest/normal.png".to_string()
    } else if id == "unknown_server" {
        "assets/minecraft/textures/misc/unknown_server.png".to_string()
    } else if matches!(
        id,
        "enchanting_table_top"
            | "enchanting_table_side"
            | "enchanting_table_bottom"
            | "bookshelf"
            | "netherrack"
            | "copper_bulb"
            | "copper_bulb_lit"
            | "redstone_torch"
            | "redstone_torch_off"
    ) {
        format!("assets/minecraft/textures/block/{id}.png")
    } else if let Some(rest) = id.strip_prefix("server_") {
        format!("assets/minecraft/textures/gui/sprites/server_list/{rest}.png")
    } else {
        format!("assets/minecraft/textures/item/{id}.png")
    }
}

fn read_zip_item_png(archive: &mut ZipArchive<File>, name: &str) -> Option<Vec<u8>> {
    let mut entry = archive.by_name(name).ok()?;
    if entry.size() == 0 || entry.size() > MAX_ITEM_ENTRY_BYTES {
        return None;
    }
    let mut buf = Vec::with_capacity(entry.size() as usize);
    entry
        .by_ref()
        .take(MAX_ITEM_ENTRY_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    ((buf.len() as u64) <= MAX_ITEM_ENTRY_BYTES && buf.starts_with(PNG_MAGIC)).then_some(buf)
}

pub(super) fn extract_fallback_items_from_zip(
    zip_path: &Path,
    source_kind: &str,
    found: &mut HashMap<String, McBlockTextureDto>,
) {
    let Ok(file) = File::open(zip_path) else {
        return;
    };
    let Ok(mut archive) = ZipArchive::new(file) else {
        return;
    };

    for &(canonical_id, rel_paths) in CANONICAL_FALLBACK_ITEMS {
        if found.contains_key(canonical_id) {
            continue;
        }
        for &rel in rel_paths {
            let png_entry = format!("assets/minecraft/textures/{rel}.png");
            let Some(png_bytes) = read_zip_item_png(&mut archive, &png_entry) else {
                continue;
            };
            found.insert(
                canonical_id.to_string(),
                McBlockTextureDto {
                    id: canonical_id.to_string(),
                    data_url: format!("data:image/png;base64,{}", BASE64_STD.encode(png_bytes)),
                    frame_time_ticks: SafeJsUint::new_saturating(0),
                    interpolate: false,
                    source_kind: source_kind.to_string(),
                },
            );
            break;
        }
    }
}

/// Extracts targeted PNG entries from a ZIP Central Directory byte slice + corresponding Data slice.
/// Works reliably even when ZIP Local File Headers have `comp_size == 0` (Java Data Descriptor bit 3).
fn extract_targets_from_cd_and_data_slices(
    cd_slice: &[u8],
    data_slice: &[u8],
    data_base_offset: u64,
    wanted_paths: &HashMap<String, ()>,
    out: &mut BTreeMap<String, Vec<u8>>,
) {
    let mut pos = 0usize;
    while pos + 46 <= cd_slice.len() {
        if &cd_slice[pos..pos + 4] != b"PK\x01\x02" {
            pos += 1;
            continue;
        }
        let method = u16::from_le_bytes(cd_slice[pos + 10..pos + 12].try_into().unwrap());
        let crc32 = u32::from_le_bytes(cd_slice[pos + 16..pos + 20].try_into().unwrap());
        let comp_size =
            u32::from_le_bytes(cd_slice[pos + 20..pos + 24].try_into().unwrap()) as usize;
        let uncomp_size =
            u32::from_le_bytes(cd_slice[pos + 24..pos + 28].try_into().unwrap()) as usize;
        let name_len =
            u16::from_le_bytes(cd_slice[pos + 28..pos + 30].try_into().unwrap()) as usize;
        let extra_len =
            u16::from_le_bytes(cd_slice[pos + 30..pos + 32].try_into().unwrap()) as usize;
        let comment_len =
            u16::from_le_bytes(cd_slice[pos + 32..pos + 34].try_into().unwrap()) as usize;
        let local_offset = u64::from(u32::from_le_bytes(
            cd_slice[pos + 42..pos + 46].try_into().unwrap(),
        ));
        let rec_end = pos + 46 + name_len + extra_len + comment_len;
        if rec_end > cd_slice.len() {
            break;
        }

        if let Ok(name) = std::str::from_utf8(&cd_slice[pos + 46..pos + 46 + name_len])
            && wanted_paths.contains_key(name)
            && comp_size > 0
            && (comp_size as u64) <= MAX_ITEM_ENTRY_BYTES
            && (uncomp_size as u64) <= MAX_ITEM_ENTRY_BYTES
            && local_offset >= data_base_offset
        {
            let rel = (local_offset - data_base_offset) as usize;
            if rel + 30 <= data_slice.len() && &data_slice[rel..rel + 4] == b"PK\x03\x04" {
                let lfh_name_len =
                    u16::from_le_bytes([data_slice[rel + 26], data_slice[rel + 27]]) as usize;
                let lfh_extra_len =
                    u16::from_le_bytes([data_slice[rel + 28], data_slice[rel + 29]]) as usize;
                let payload_start = rel + 30 + lfh_name_len + lfh_extra_len;
                let payload_end = payload_start.saturating_add(comp_size);
                if payload_end <= data_slice.len() {
                    let comp_payload = &data_slice[payload_start..payload_end];
                    let decoded_opt = match method {
                        0 => Some(comp_payload.to_vec()),
                        8 => {
                            let mut dec = DeflateDecoder::new(comp_payload);
                            let mut buf = Vec::with_capacity(uncomp_size);
                            dec.by_ref()
                                .take(MAX_ITEM_ENTRY_BYTES + 1)
                                .read_to_end(&mut buf)
                                .ok()
                                .map(|_| buf)
                        }
                        _ => None,
                    };
                    if let Some(png) = decoded_opt
                        && png.len() == uncomp_size
                        && crc32_ieee(&png) == crc32
                        && png.starts_with(PNG_MAGIC)
                    {
                        out.insert(name.to_string(), png);
                    }
                }
            }
        }
        pos = rec_end;
    }
}

fn write_items_zip_atomic(target: &Path, entries: &BTreeMap<String, Vec<u8>>) -> bool {
    if entries.len() < 3 {
        return false;
    }
    let Some(parent) = target.parent() else {
        return false;
    };
    if fs::create_dir_all(parent).is_err() {
        return false;
    }
    let mut cursor = Cursor::new(Vec::with_capacity(12 * 1024));
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, bytes) in entries {
            if zw.start_file(name, opts).is_err() || zw.write_all(bytes).is_err() {
                return false;
            }
        }
        if zw.finish().is_err() {
            return false;
        }
    }
    let tmp = target.with_extension(format!("tmp.{}", std::process::id()));
    clear_readonly_if_exists(&tmp);
    if fs::write(&tmp, cursor.into_inner()).is_err() {
        return false;
    }
    clear_readonly_if_exists(target);
    let _ = fs::remove_file(target);
    if fs::rename(&tmp, target).is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    prune_stale_visual_cache_files(parent);
    true
}

async fn fetch_range_slice(net: &NetClient, url: &str, range: (u64, u64)) -> Option<Vec<u8>> {
    let hdr = format!("bytes={}-{}", range.0, range.1);
    let resp = net
        .send_request_with_proxy_bypass(
            false,
            Duration::from_secs(12),
            "获取官方原版 UI 精灵切片",
            |client| client.get(url).header(RANGE, &hdr),
        )
        .await
        .ok()?;
    if resp.status() != StatusCode::PARTIAL_CONTENT {
        return None;
    }
    core_net::read_bounded_bytes(
        resp,
        MAX_UI_RANGE_SLICE_BYTES,
        Duration::from_secs(12),
        "official_ui_range",
    )
    .await
    .ok()
}

fn discover_all_local_client_jars(roots: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut jars = Vec::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir_path = entry.path();
            if !dir_path.is_dir() {
                continue;
            }
            let ver_name = entry.file_name().to_string_lossy().to_string();
            let jar_path = dir_path.join(format!("{ver_name}.jar"));
            if let Ok(meta) = fs::metadata(&jar_path)
                && meta.is_file()
                && meta.len() > 2 * 1024 * 1024
            {
                jars.push((ver_name, jar_path));
            }
        }
    }
    // Prefer modern 1.21+ / 1.20.2+ client JARs first so split GUI sprites are found immediately
    jars.sort_by(|a, b| b.0.cmp(&a.0));
    jars
}

/// Ensures `official_items_v6.dat` (official `16x16` Mojang item sprites, `entity/chest/normal.png`,
/// `enchanting_table_*`, `netherrack`, and `server_list` ping/join GUI sprites) exists locally.
/// Seeds with `0` network traffic across local client `.jar`s, or fetches verified Range slices
/// from `BMCLAPI -> Mojang` `1.21.4.jar`.
pub async fn ensure_official_fallback_items_cache(
    paths: &ResolvedAppPaths,
    net: &NetClient,
    cache: &VisualAssetCache,
) {
    let _guard = cache.lock_fallback_items().await;
    let paths_probe = paths.clone();
    let target = sealed_fallback_items_path(paths);
    let target_probe = target.clone();

    let (already_ready, local_entries) =
        tokio::task::spawn_blocking(move || -> (bool, BTreeMap<String, Vec<u8>>) {
            if target_probe.is_file() {
                if let Some(parent) = target_probe.parent() {
                    prune_stale_visual_cache_files(parent);
                }
                return (true, BTreeMap::new());
            }

            let roots = super::bootstrap::discover_all_local_version_roots(&paths_probe);
            let mut found = BTreeMap::new();
            for (_, jar_path) in discover_all_local_client_jars(&roots) {
                let Ok(f) = File::open(&jar_path) else {
                    continue;
                };
                let Ok(mut archive) = ZipArchive::new(f) else {
                    continue;
                };
                for &(id, rel_paths) in CANONICAL_FALLBACK_ITEMS {
                    let canonical_key = canonical_entry_path(id);
                    if found.contains_key(&canonical_key) {
                        continue;
                    }
                    for &rel in rel_paths {
                        let entry_name = format!("assets/minecraft/textures/{rel}.png");
                        if let Some(bytes) = read_zip_item_png(&mut archive, &entry_name) {
                            found.insert(canonical_key, bytes);
                            break;
                        }
                    }
                }
                if found.len() == CANONICAL_FALLBACK_ITEMS.len() {
                    break;
                }
            }
            if found.len() >= CANONICAL_FALLBACK_ITEMS.len() - 1
                && write_items_zip_atomic(&target_probe, &found)
            {
                return (true, found);
            }
            (false, found)
        })
        .await
        .unwrap_or_else(|_| (false, BTreeMap::new()));

    if already_ready {
        if !local_entries.is_empty() {
            cache.clear_cached_packs();
        }
        return;
    }

    // Network path: verified CD + Data Range slices from BMCLAPI -> Mojang official `1.21.4.jar`
    let candidates: [&str; 2] = match net.mirror_preference() {
        MirrorPreference::OfficialOnly | MirrorPreference::OfficialFirst => {
            [V1214_OFFICIAL_CLIENT_URL, V1214_BMCLAPI_CLIENT_URL]
        }
        MirrorPreference::SmartDomestic => [V1214_BMCLAPI_CLIENT_URL, V1214_OFFICIAL_CLIENT_URL],
    };

    let wanted: HashMap<String, ()> = CANONICAL_FALLBACK_ITEMS
        .iter()
        .map(|(id, _)| (canonical_entry_path(id), ()))
        .collect();

    let only_missing_server_list = !local_entries.is_empty()
        && CANONICAL_FALLBACK_ITEMS.iter().all(|(id, _)| {
            id.starts_with("server_") || local_entries.contains_key(&canonical_entry_path(id))
        });

    for url in candidates {
        let mut entries = local_entries.clone();
        if only_missing_server_list {
            let (sl_cd, sl_data) = tokio::join!(
                fetch_range_slice(net, url, V1214_SERVER_LIST_CD_RANGE),
                fetch_range_slice(net, url, V1214_SERVER_LIST_DATA_RANGE),
            );
            if let (Some(scd), Some(sdata)) = (sl_cd, sl_data) {
                extract_targets_from_cd_and_data_slices(
                    &scd,
                    &sdata,
                    V1214_SERVER_LIST_DATA_RANGE.0,
                    &wanted,
                    &mut entries,
                );
            }
        } else {
            let (items_cd, items_data, chest_cd, chest_data, ench_cd, ench_data, sl_cd, sl_data) = tokio::join!(
                fetch_range_slice(net, url, V1214_ITEMS_CD_RANGE),
                fetch_range_slice(net, url, V1214_ITEMS_DATA_RANGE),
                fetch_range_slice(net, url, V1214_CHEST_CD_RANGE),
                fetch_range_slice(net, url, V1214_CHEST_DATA_RANGE),
                fetch_range_slice(net, url, V1214_ENCHANT_BLOCKS_CD_RANGE),
                fetch_range_slice(net, url, V1214_ENCHANT_BLOCKS_DATA_RANGE),
                fetch_range_slice(net, url, V1214_SERVER_LIST_CD_RANGE),
                fetch_range_slice(net, url, V1214_SERVER_LIST_DATA_RANGE),
            );
            let (Some(icd), Some(idata)) = (items_cd, items_data) else {
                continue;
            };
            extract_targets_from_cd_and_data_slices(
                &icd,
                &idata,
                V1214_ITEMS_DATA_RANGE.0,
                &wanted,
                &mut entries,
            );
            for (cd_opt, data_opt, base_off) in [
                (chest_cd, chest_data, V1214_CHEST_DATA_RANGE.0),
                (ench_cd, ench_data, V1214_ENCHANT_BLOCKS_DATA_RANGE.0),
                (sl_cd, sl_data, V1214_SERVER_LIST_DATA_RANGE.0),
            ] {
                if let (Some(cd), Some(data)) = (cd_opt, data_opt) {
                    extract_targets_from_cd_and_data_slices(
                        &cd,
                        &data,
                        base_off,
                        &wanted,
                        &mut entries,
                    );
                }
            }
        }
        if entries.len() >= CANONICAL_FALLBACK_ITEMS.len() - 2 {
            let target_w = target.clone();
            let count = entries.len();
            let wrote =
                tokio::task::spawn_blocking(move || write_items_zip_atomic(&target_w, &entries))
                    .await
                    .unwrap_or(false);
            if wrote {
                cache.clear_cached_packs();
                debug!(
                    url,
                    count, "Cached official 1.21.4 UI & fallback item sprites"
                );
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual_assets::procedural_blocks::encode_rgba_png;

    #[test]
    fn extracts_official_ui_sprites_and_chest_from_cd_and_data_slices() {
        let png_16 = encode_rgba_png(16, 16, &[190u8; 16 * 16 * 4]);
        let png_64 = encode_rgba_png(64, 64, &[140u8; 64 * 64 * 4]);

        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for &(id, _) in CANONICAL_FALLBACK_ITEMS {
                let name = canonical_entry_path(id);
                zw.start_file(&name, opts).unwrap();
                if id == "chest_normal" {
                    zw.write_all(&png_64).unwrap();
                } else {
                    zw.write_all(&png_16).unwrap();
                }
            }
            zw.finish().unwrap();
        }
        let jar = cursor.into_inner();
        let eocd_pos = jar
            .windows(4)
            .rposition(|w| w == [0x50, 0x4B, 0x05, 0x06])
            .unwrap();
        let cd_size =
            u32::from_le_bytes(jar[eocd_pos + 12..eocd_pos + 16].try_into().unwrap()) as usize;
        let cd_off =
            u32::from_le_bytes(jar[eocd_pos + 16..eocd_pos + 20].try_into().unwrap()) as usize;

        let wanted: HashMap<String, ()> = CANONICAL_FALLBACK_ITEMS
            .iter()
            .map(|(id, _)| (canonical_entry_path(id), ()))
            .collect();
        let mut out = BTreeMap::new();
        extract_targets_from_cd_and_data_slices(
            &jar[cd_off..cd_off + cd_size],
            &jar[..cd_off],
            0,
            &wanted,
            &mut out,
        );
        assert_eq!(out.len(), CANONICAL_FALLBACK_ITEMS.len());
        assert!(out.contains_key("assets/minecraft/textures/entity/chest/normal.png"));
        assert!(out.contains_key("assets/minecraft/textures/item/compass_16.png"));
        assert!(out.contains_key("assets/minecraft/textures/item/lapis_lazuli.png"));
        assert!(out.contains_key("assets/minecraft/textures/block/enchanting_table_top.png"));
        assert!(out.contains_key("assets/minecraft/textures/block/enchanting_table_side.png"));
        assert!(out.contains_key("assets/minecraft/textures/item/flint_and_steel.png"));
        assert!(out.contains_key("assets/minecraft/textures/block/netherrack.png"));
        assert!(out.contains_key("assets/minecraft/textures/misc/unknown_server.png"));
        assert!(out.contains_key("assets/minecraft/textures/gui/sprites/server_list/ping_5.png"));
        assert!(out.contains_key("assets/minecraft/textures/gui/sprites/server_list/join.png"));
        assert!(out.contains_key("assets/minecraft/textures/item/armor_stand.png"));
        assert!(out.contains_key("assets/minecraft/textures/item/diamond.png"));
        assert!(out.contains_key("assets/minecraft/textures/item/cauldron.png"));
        assert!(out.contains_key("assets/minecraft/textures/item/experience_bottle.png"));
        assert!(out.contains_key("assets/minecraft/textures/item/repeater.png"));
        assert!(out.contains_key("assets/minecraft/textures/item/lava_bucket.png"));
        assert!(out.contains_key("assets/minecraft/textures/block/copper_bulb.png"));
        assert!(out.contains_key("assets/minecraft/textures/block/copper_bulb_lit.png"));
        assert!(out.contains_key("assets/minecraft/textures/block/redstone_torch.png"));
        assert!(out.contains_key("assets/minecraft/textures/block/redstone_torch_off.png"));
    }
}
