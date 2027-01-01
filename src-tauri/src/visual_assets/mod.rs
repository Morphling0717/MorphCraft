pub mod bootstrap;
pub mod catalog_cache;
pub mod fallback_items;
pub mod media_protocol;
pub mod memory_lru;
pub mod procedural_blocks;
pub mod skin_avatar;

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use core_types::{ResolvedAppPaths, SafeJsUint};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use specta::Type;
use zip::ZipArchive;

use self::procedural_blocks::generate_procedural_block_texture;

pub(crate) const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_TEXTURE_ENTRY_BYTES: u64 = 256 * 1024;

pub const CANONICAL_VOXEL_BLOCKS: &[(&str, &[&str])] = &[
    ("deepslate_tiles", &["deepslate_tiles"]),
    ("chiseled_deepslate", &["chiseled_deepslate"]),
    ("deepslate_bricks", &["deepslate_bricks"]),
    ("obsidian", &["obsidian"]),
    ("crying_obsidian", &["crying_obsidian"]),
    ("oxidized_cut_copper", &["oxidized_cut_copper"]),
    ("copper_bulb_lit", &["copper_bulb_lit"]),
    ("tuff_bricks", &["tuff_bricks"]),
    ("amethyst_block", &["amethyst_block"]),
    ("calcite", &["calcite"]),
    ("moss_block", &["moss_block"]),
    ("grass_block_top", &["grass_block_top", "grass_top"]),
    ("grass_block_side", &["grass_block_side", "grass_side"]),
    ("dirt", &["dirt"]),
    ("stone", &["stone"]),
    ("emerald_block", &["emerald_block"]),
    ("gold_block", &["gold_block"]),
    ("iron_block", &["iron_block"]),
    ("oak_planks", &["oak_planks", "planks_oak"]),
    ("crafting_table_top", &["crafting_table_top"]),
    ("crafting_table_front", &["crafting_table_front"]),
    ("crafting_table_side", &["crafting_table_side"]),
    ("oak_log", &["oak_log", "log_oak"]),
    ("oak_log_top", &["oak_log_top", "log_oak_top"]),
    ("stone_bricks", &["stone_bricks", "stonebrick"]),
    ("cobblestone", &["cobblestone"]),
    ("redstone_lamp_on", &["redstone_lamp_on", "redstone_lamp"]),
    ("cartography_table_top", &["cartography_table_top"]),
    ("cartography_table_side1", &["cartography_table_side1"]),
    (
        "chiseled_bookshelf_occupied",
        &["chiseled_bookshelf_occupied", "bookshelf"],
    ),
    ("basalt_side", &["basalt_side"]),
    ("tinted_glass", &["tinted_glass", "glass"]),
    ("lava_still", &["lava_still"]),
    ("nether_portal", &["nether_portal", "portal"]),
];

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McBlockTextureDto {
    pub id: String,
    pub data_url: String,
    pub frame_time_ticks: SafeJsUint,
    pub interpolate: bool,
    pub source_kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McNativeTexturePackDto {
    pub source_label: String,
    pub blocks: Vec<McBlockTextureDto>,
    pub fallback_items: Vec<McBlockTextureDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorldSavePreviewDto {
    pub folder_name: String,
    pub icon_media_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstanceVisualMediaDto {
    pub instance_id: String,
    pub hero_screenshot_key: Option<String>,
    pub recent_screenshot_keys: Vec<String>,
    pub screenshot_count: SafeJsUint,
    pub world_saves: Vec<WorldSavePreviewDto>,
    pub world_count: SafeJsUint,
    pub mod_icon_keys: Vec<String>,
    pub mod_count: SafeJsUint,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AccountSkinAvatarDto {
    pub account_id: String,
    pub character_name: String,
    pub skin_data_url: String,
    pub cape_data_url: Option<String>,
    pub slim_arms: bool,
    pub has_custom_skin: bool,
    pub is_fallback: bool,
}

#[derive(Default)]
pub struct VisualAssetCache {
    texture_packs: RwLock<HashMap<String, Arc<McNativeTexturePackDto>>>,
    instance_game_dirs: RwLock<HashMap<String, PathBuf>>,
    pub media_bytes: memory_lru::McmediaSmallByteCache,
    pub skin_avatars: memory_lru::SkinAvatarLruCache,
    pub media_summaries: memory_lru::VisualMediaSummaryCache,
    bootstrap_lock: tokio::sync::Mutex<()>,
    fallback_items_lock: tokio::sync::Mutex<()>,
}

impl VisualAssetCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn lock_bootstrap(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.bootstrap_lock.lock().await
    }

    pub async fn lock_fallback_items(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.fallback_items_lock.lock().await
    }

    pub fn clear_cached_packs(&self) {
        self.texture_packs.write().clear();
        self.skin_avatars.invalidate("default-steve");
    }

    pub fn register_instance_game_dir(&self, instance_id: &str, game_dir: PathBuf) {
        self.instance_game_dirs
            .write()
            .insert(instance_id.to_string(), game_dir);
    }

    pub fn remove_instance_game_dir(&self, instance_id: &str) {
        self.instance_game_dirs.write().remove(instance_id);
        self.media_summaries.invalidate(instance_id);
        self.media_bytes
            .invalidate_prefix(&format!("save-icon/{instance_id}/"));
        self.media_bytes
            .invalidate_prefix(&format!("screenshot/{instance_id}/"));
    }

    pub fn lookup_instance_game_dir(&self, instance_id: &str) -> Option<PathBuf> {
        self.instance_game_dirs.read().get(instance_id).cloned()
    }

    pub fn get_cached_pack(&self, key: &str) -> Option<Arc<McNativeTexturePackDto>> {
        self.texture_packs.read().get(key).cloned()
    }

    pub fn insert_cached_pack(&self, key: String, pack: Arc<McNativeTexturePackDto>) {
        let mut guard = self.texture_packs.write();
        if guard.len() >= 16 {
            guard.clear();
        }
        guard.insert(key, pack);
    }
}

#[derive(Debug, Deserialize)]
struct McmetaRoot {
    animation: Option<McmetaAnimation>,
}

#[derive(Debug, Deserialize)]
struct McmetaAnimation {
    #[serde(default = "default_frametime")]
    frametime: u64,
    #[serde(default)]
    interpolate: bool,
}

fn default_frametime() -> u64 {
    1
}

fn read_zip_entry_bounded(archive: &mut ZipArchive<File>, name: &str) -> Option<Vec<u8>> {
    let mut entry = archive.by_name(name).ok()?;
    if entry.size() == 0 || entry.size() > MAX_TEXTURE_ENTRY_BYTES {
        return None;
    }
    let mut buf = Vec::with_capacity(entry.size() as usize);
    entry
        .by_ref()
        .take(MAX_TEXTURE_ENTRY_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if (buf.len() as u64) > MAX_TEXTURE_ENTRY_BYTES {
        return None;
    }
    Some(buf)
}

fn extract_blocks_from_zip(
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

    for &(canonical_id, aliases) in CANONICAL_VOXEL_BLOCKS {
        if found.contains_key(canonical_id) {
            continue;
        }
        for &alias in aliases {
            for folder in ["block", "blocks"] {
                let png_entry = format!("assets/minecraft/textures/{folder}/{alias}.png");
                let Some(png_bytes) = read_zip_entry_bounded(&mut archive, &png_entry) else {
                    continue;
                };
                if !png_bytes.starts_with(PNG_MAGIC) {
                    continue;
                }
                let mcmeta_entry = format!("{png_entry}.mcmeta");
                let (frame_time_ticks, interpolate) = if let Some(meta_bytes) =
                    read_zip_entry_bounded(&mut archive, &mcmeta_entry)
                    && let Ok(parsed) = serde_json::from_slice::<McmetaRoot>(&meta_bytes)
                    && let Some(anim) = parsed.animation
                {
                    (anim.frametime.max(1), anim.interpolate)
                } else {
                    (0, false)
                };

                found.insert(
                    canonical_id.to_string(),
                    McBlockTextureDto {
                        id: canonical_id.to_string(),
                        data_url: format!("data:image/png;base64,{}", BASE64_STD.encode(png_bytes)),
                        frame_time_ticks: SafeJsUint::new_saturating(frame_time_ticks),
                        interpolate,
                        source_kind: source_kind.to_string(),
                    },
                );
                break;
            }
            if found.contains_key(canonical_id) {
                break;
            }
        }
    }
}

pub(crate) fn discover_system_minecraft_versions_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var_os("APPDATA")?;
        Some(PathBuf::from(appdata).join(".minecraft").join("versions"))
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join("Library/Application Support/minecraft/versions"))
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join(".minecraft").join("versions"))
    }
}

pub(crate) fn find_best_local_client_jar(versions_dirs: &[PathBuf]) -> Option<(String, PathBuf)> {
    let mut candidates: Vec<(u64, String, PathBuf)> = Vec::new();
    for root in versions_dirs {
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
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                candidates.push((mtime, ver_name, jar_path));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    candidates
        .into_iter()
        .next()
        .map(|(_, ver, path)| (ver, path))
}

fn collect_active_resourcepack_zips(instance_game_dir: Option<&Path>) -> Vec<(String, PathBuf)> {
    let Some(dir) = instance_game_dir else {
        return Vec::new();
    };
    let rp_dir = dir.join("resourcepacks");
    let Ok(entries) = fs::read_dir(rp_dir) else {
        return Vec::new();
    };
    let mut packs: Vec<(u64, String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let lower = name.to_ascii_lowercase();
        if !path.is_file() || lower.ends_with(".disabled") || !lower.ends_with(".zip") {
            continue;
        }
        let mtime = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        packs.push((mtime, name.trim_end_matches(".zip").to_string(), path));
    }
    packs.sort_by_key(|b| std::cmp::Reverse(b.0));
    packs
        .into_iter()
        .take(3)
        .map(|(_, label, p)| (label, p))
        .collect()
}

pub fn load_or_extract_mc_textures(
    paths: &ResolvedAppPaths,
    instance_game_dir: Option<&Path>,
    preferred_mc_version: Option<&str>,
    cache: &VisualAssetCache,
) -> Arc<McNativeTexturePackDto> {
    let version_roots = self::bootstrap::discover_all_local_version_roots(paths);

    let preferred_jar = preferred_mc_version.and_then(|ver| {
        for root in &version_roots {
            let candidate = root.join(ver).join(format!("{ver}.jar"));
            if candidate.is_file() {
                return Some((ver.to_string(), candidate));
            }
        }
        None
    });

    let client_jar = preferred_jar.or_else(|| find_best_local_client_jar(&version_roots));
    let resourcepacks = collect_active_resourcepack_zips(instance_game_dir);
    let sealed_bundle = self::bootstrap::sealed_visual_bundle_path(paths);
    let baseline_bundle = sealed_bundle.is_file().then_some(sealed_bundle);
    let sealed_items = self::fallback_items::sealed_fallback_items_path(paths);
    let baseline_items = sealed_items.is_file().then_some(sealed_items);

    let cache_key = format!(
        "jar:{}|base:{}|items:{}|packs:{}",
        client_jar
            .as_ref()
            .map(|(_, p)| p.display().to_string())
            .unwrap_or_else(|| "none".to_string()),
        baseline_bundle
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "none".to_string()),
        baseline_items
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "none".to_string()),
        resourcepacks
            .iter()
            .map(|(_, p)| p.display().to_string())
            .collect::<Vec<_>>()
            .join(";")
    );

    if let Some(hit) = cache.get_cached_pack(&cache_key) {
        return hit;
    }

    let pack = build_texture_pack_with_baseline_and_items(
        client_jar.as_ref(),
        baseline_bundle.as_deref(),
        baseline_items.as_deref(),
        &resourcepacks,
    );
    let arc = Arc::new(pack);
    cache.insert_cached_pack(cache_key, arc.clone());
    arc
}

pub fn build_texture_pack_from_sources(
    client_jar: Option<&(String, PathBuf)>,
    resourcepacks: &[(String, PathBuf)],
) -> McNativeTexturePackDto {
    build_texture_pack_with_baseline_and_items(client_jar, None, None, resourcepacks)
}

pub fn build_texture_pack_with_baseline(
    client_jar: Option<&(String, PathBuf)>,
    baseline_bundle: Option<&Path>,
    resourcepacks: &[(String, PathBuf)],
) -> McNativeTexturePackDto {
    build_texture_pack_with_baseline_and_items(client_jar, baseline_bundle, None, resourcepacks)
}

fn build_texture_pack_with_baseline_and_items(
    client_jar: Option<&(String, PathBuf)>,
    baseline_bundle: Option<&Path>,
    baseline_items: Option<&Path>,
    resourcepacks: &[(String, PathBuf)],
) -> McNativeTexturePackDto {
    let mut found: HashMap<String, McBlockTextureDto> = HashMap::new();
    let mut found_items: HashMap<String, McBlockTextureDto> = HashMap::new();
    let mut used_pack_label: Option<String> = None;

    for (label, zip_path) in resourcepacks {
        let before = found.len();
        extract_blocks_from_zip(zip_path, "resourcepack", &mut found);
        self::fallback_items::extract_fallback_items_from_zip(
            zip_path,
            "resourcepack",
            &mut found_items,
        );
        if found.len() > before && used_pack_label.is_none() {
            used_pack_label = Some(label.clone());
        }
    }

    let mut used_jar_label: Option<String> = None;
    if let Some((ver, jar_path)) = client_jar {
        let before = found.len();
        extract_blocks_from_zip(jar_path, "client_jar", &mut found);
        self::fallback_items::extract_fallback_items_from_zip(
            jar_path,
            "client_jar",
            &mut found_items,
        );
        if found.len() > before {
            used_jar_label = Some(format!("Minecraft {ver}"));
        }
    }

    if let Some(bundle_path) = baseline_bundle {
        let before = found.len();
        extract_blocks_from_zip(bundle_path, "client_jar", &mut found);
        if found.len() > before && used_jar_label.is_none() {
            used_jar_label = Some("Minecraft 1.21.4".to_string());
        }
    }

    if let Some(items_path) = baseline_items {
        self::fallback_items::extract_fallback_items_from_zip(
            items_path,
            "client_jar",
            &mut found_items,
        );
    }

    let mut blocks = Vec::with_capacity(CANONICAL_VOXEL_BLOCKS.len());
    for &(canonical_id, _) in CANONICAL_VOXEL_BLOCKS {
        if let Some(tex) = found.remove(canonical_id) {
            blocks.push(tex);
        } else {
            let (data_url, ticks) = generate_procedural_block_texture(canonical_id);
            blocks.push(McBlockTextureDto {
                id: canonical_id.to_string(),
                data_url,
                frame_time_ticks: SafeJsUint::new_saturating(ticks),
                interpolate: false,
                source_kind: "procedural".to_string(),
            });
        }
    }

    for extra_block_id in [
        "enchanting_table_top",
        "enchanting_table_side",
        "enchanting_table_bottom",
        "bookshelf",
        "netherrack",
    ] {
        if let Some(tex) = found_items.get(extra_block_id) {
            blocks.push(tex.clone());
        }
    }

    let mut fallback_items =
        Vec::with_capacity(self::fallback_items::CANONICAL_FALLBACK_ITEMS.len());
    for &(item_id, _) in self::fallback_items::CANONICAL_FALLBACK_ITEMS {
        if let Some(tex) = found_items.remove(item_id) {
            fallback_items.push(tex);
        }
    }

    let source_label = match (used_pack_label, used_jar_label) {
        (Some(rp), Some(jar)) => format!("{rp} · {jar}"),
        (Some(rp), None) => rp,
        (None, Some(jar)) => jar,
        (None, None) => "内置像素岩层".to_string(),
    };

    McNativeTexturePackDto {
        source_label,
        blocks,
        fallback_items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn extracts_block_textures_and_mcmeta_from_synthetic_jar_and_falls_back_to_procedural() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let jar_path = tmp.path().join("1.20.1.jar");
        let rp_path = tmp.path().join("StayTrue.zip");

        let jar_png = procedural_blocks::encode_rgba_png(16, 64, &[120u8; 16 * 64 * 4]);
        let rp_png = procedural_blocks::encode_rgba_png(16, 16, &[200u8; 16 * 16 * 4]);

        {
            let f = File::create(&jar_path).unwrap();
            let mut zip = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zip.start_file("assets/minecraft/textures/block/nether_portal.png", opts)
                .unwrap();
            zip.write_all(&jar_png).unwrap();
            zip.start_file(
                "assets/minecraft/textures/block/nether_portal.png.mcmeta",
                opts,
            )
            .unwrap();
            zip.write_all(br#"{"animation":{"frametime":5,"interpolate":true}}"#)
                .unwrap();
            // Legacy 1.12 path compatibility (`blocks/grass_side.png`)
            zip.start_file("assets/minecraft/textures/blocks/grass_side.png", opts)
                .unwrap();
            zip.write_all(&rp_png).unwrap();
            zip.finish().unwrap();
        }

        {
            let f = File::create(&rp_path).unwrap();
            let mut zip = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zip.start_file("assets/minecraft/textures/block/deepslate_tiles.png", opts)
                .unwrap();
            zip.write_all(&rp_png).unwrap();
            zip.finish().unwrap();
        }

        let jar_entry = ("1.20.1".to_string(), jar_path);
        let rp_entries = vec![("StayTrue".to_string(), rp_path)];
        let pack = build_texture_pack_from_sources(Some(&jar_entry), &rp_entries);

        assert_eq!(pack.source_label, "StayTrue · Minecraft 1.20.1");
        assert_eq!(pack.blocks.len(), CANONICAL_VOXEL_BLOCKS.len());

        let deepslate = pack
            .blocks
            .iter()
            .find(|b| b.id == "deepslate_tiles")
            .unwrap();
        assert_eq!(deepslate.source_kind, "resourcepack");
        assert!(deepslate.data_url.starts_with("data:image/png;base64,"));

        let portal = pack
            .blocks
            .iter()
            .find(|b| b.id == "nether_portal")
            .unwrap();
        assert_eq!(portal.source_kind, "client_jar");
        assert_eq!(portal.frame_time_ticks, SafeJsUint::new_saturating(5));
        assert!(portal.interpolate);

        let grass = pack
            .blocks
            .iter()
            .find(|b| b.id == "grass_block_side")
            .unwrap();
        assert_eq!(grass.source_kind, "client_jar");

        let copper = pack
            .blocks
            .iter()
            .find(|b| b.id == "oxidized_cut_copper")
            .unwrap();
        assert_eq!(copper.source_kind, "procedural");
        assert!(copper.data_url.starts_with("data:image/png;base64,"));
    }
}
