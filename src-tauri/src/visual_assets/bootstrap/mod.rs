pub mod range_zip;

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use core_net::{MirrorPreference, NetClient};
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskKind, TaskRegistry};
use serde::{Deserialize, Serialize};
use specta::Type;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use self::range_zip::{
    fetch_bundle_from_candidates, has_all_required_entries, try_extract_complete_bundle_from_reader,
};
use super::{
    CANONICAL_VOXEL_BLOCKS, PNG_MAGIC, VisualAssetCache, discover_system_minecraft_versions_dir,
    find_best_local_client_jar,
};

const SEALED_CACHE_DIR_NAME: &str = "basecamp_visuals_v1";
const SEALED_BUNDLE_FILENAME: &str = "official_basecamp_v1.dat";
pub(super) const STEVE_ENTRY: &str = "assets/minecraft/textures/entity/player/wide/steve.png";
pub(super) const ALEX_ENTRY: &str = "assets/minecraft/textures/entity/player/slim/alex.png";
pub(super) const MAX_SINGLE_ENTRY_BYTES: usize = 256 * 1024;

pub const V1214_BMCLAPI_CLIENT_URL: &str = "https://bmclapi2.bangbang93.com/version/1.21.4/client";
pub const V1214_OFFICIAL_CLIENT_URL: &str =
    "https://piston-data.mojang.com/v1/objects/a7e5a6024bfd3cd614625aa05629adf760020304/client.jar";
pub const V1214_CLIENT_SHA1: &str = "a7e5a6024bfd3cd614625aa05629adf760020304";
pub const V1214_CD_RANGE: (u64, u64) = (26_407_968, 26_522_132);
pub const V1214_DATA_RANGE: (u64, u64) = (7_627_987, 8_082_770);
pub const V1214_RANGE_TOTAL_BYTES: u64 =
    (V1214_CD_RANGE.1 - V1214_CD_RANGE.0 + 1) + (V1214_DATA_RANGE.1 - V1214_DATA_RANGE.0 + 1);
pub const EXPECTED_V1214_BUNDLE_SHA256: &str =
    "57d6c3a762f62903d2e687a1836d5aef3c5e2f5f635abae8a181474016fdb79c";

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VisualBootstrapStatusDto {
    pub ready: bool,
    pub source_label: Option<String>,
}

pub fn sealed_visual_bundle_path(paths: &ResolvedAppPaths) -> PathBuf {
    paths
        .store_dir
        .join("caches")
        .join(SEALED_CACHE_DIR_NAME)
        .join(SEALED_BUNDLE_FILENAME)
}

fn vanilla_skin_cache_paths(paths: &ResolvedAppPaths) -> (PathBuf, PathBuf) {
    let dir = paths.store_dir.join("caches").join("skins");
    (
        dir.join("_vanilla_steve.png"),
        dir.join("_vanilla_alex.png"),
    )
}

pub(super) fn clear_readonly_if_exists(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

pub(super) fn prune_stale_visual_cache_files(cache_dir: &Path) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() && !meta.file_type().is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let is_superseded_items = name.starts_with("official_items_v")
            && name.ends_with(".dat")
            && name != super::fallback_items::SEALED_ITEMS_BUNDLE_FILENAME;
        let is_superseded_basecamp = name.starts_with("official_basecamp_v")
            && name.ends_with(".dat")
            && name != SEALED_BUNDLE_FILENAME;
        let is_leftover_tmp = name.contains(".tmp.");
        if is_superseded_items || is_superseded_basecamp || is_leftover_tmp {
            if !meta.file_type().is_symlink() {
                clear_readonly_if_exists(&path);
            }
            let _ = fs::remove_file(&path);
        }
    }
}

fn seal_file_readonly(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_readonly(true);
        let _ = fs::set_permissions(path, perms);
    }
}

fn hide_cache_dir_on_windows(dir: &Path) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, SetFileAttributesW,
        };
        let wide: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let _ = SetFileAttributesW(
                wide.as_ptr(),
                FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = dir;
    }
}

fn atomic_write_sealed(target: &Path, bytes: &[u8]) -> AppResult<()> {
    let parent = target.parent().ok_or_else(|| AppError::InvalidPath {
        path: target.display().to_string(),
        reason: "缓存目标缺少父目录".to_string(),
    })?;
    fs::create_dir_all(parent)
        .map_err(|e| AppError::io(format!("创建视觉缓存目录 {}", parent.display()), e))?;

    let tmp_path = target.with_extension(format!("tmp.{}", std::process::id()));
    clear_readonly_if_exists(&tmp_path);
    fs::write(&tmp_path, bytes)
        .map_err(|e| AppError::io(format!("写入视觉缓存临时文件 {}", tmp_path.display()), e))?;

    clear_readonly_if_exists(target);
    if let Err(e) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(target);
        fs::rename(&tmp_path, target).map_err(|e2| {
            let _ = fs::remove_file(&tmp_path);
            AppError::io(format!("原子提交视觉缓存 {} ({e})", target.display()), e2)
        })?;
    }
    seal_file_readonly(target);
    Ok(())
}

pub fn seal_visual_cache_bundle(
    paths: &ResolvedAppPaths,
    entries: &BTreeMap<String, Vec<u8>>,
) -> AppResult<()> {
    if !has_all_required_entries(entries) {
        return Err(AppError::Validation(
            "官方基础材质包条目不完整，拒绝写入缓存".to_string(),
        ));
    }

    let mut zip_buf = Cursor::new(Vec::with_capacity(32 * 1024));
    {
        let mut writer = ZipWriter::new(&mut zip_buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, bytes) in entries {
            writer
                .start_file(name, opts)
                .map_err(|e| AppError::Internal(format!("封装基础材质条目失败: {e}")))?;
            writer
                .write_all(bytes)
                .map_err(|e| AppError::io("写入基础材质内存缓冲", e))?;
        }
        writer
            .finish()
            .map_err(|e| AppError::Internal(format!("完成基础材质归档失败: {e}")))?;
    }

    let bundle_path = sealed_visual_bundle_path(paths);
    atomic_write_sealed(&bundle_path, &zip_buf.into_inner())?;
    if let Some(cache_dir) = bundle_path.parent() {
        prune_stale_visual_cache_files(cache_dir);
        hide_cache_dir_on_windows(cache_dir);
    }

    let (steve_path, alex_path) = vanilla_skin_cache_paths(paths);
    if let Some(steve) = entries.get(STEVE_ENTRY) {
        atomic_write_sealed(&steve_path, steve)?;
    }
    if let Some(alex) = entries.get(ALEX_ENTRY) {
        atomic_write_sealed(&alex_path, alex)?;
    }
    Ok(())
}

/// Verifies on-disk integrity of the sealed 25 KB official visual cache in O(1) (~1ms).
/// Also self-heals `_vanilla_steve.png` / `_vanilla_alex.png` directly from the sealed bundle
/// if only the skin cache files were removed.
pub fn is_sealed_visual_cache_intact(paths: &ResolvedAppPaths) -> bool {
    let bundle_path = sealed_visual_bundle_path(paths);
    let Ok(file) = File::open(&bundle_path) else {
        return false;
    };
    let Ok(mut archive) = ZipArchive::new(file) else {
        return false;
    };

    for &(canonical_id, _) in CANONICAL_VOXEL_BLOCKS {
        let key = format!("assets/minecraft/textures/block/{canonical_id}.png");
        if archive.by_name(&key).is_err() {
            return false;
        }
    }

    let read_skin_from_bundle =
        |arch: &mut ZipArchive<File>, entry_name: &str| -> Option<Vec<u8>> {
            let mut entry = arch.by_name(entry_name).ok()?;
            if entry.size() == 0 || (entry.size() as usize) > MAX_SINGLE_ENTRY_BYTES {
                return None;
            }
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut buf).ok()?;
            buf.starts_with(PNG_MAGIC).then_some(buf)
        };

    let Some(steve_bytes) = read_skin_from_bundle(&mut archive, STEVE_ENTRY) else {
        return false;
    };
    let Some(alex_bytes) = read_skin_from_bundle(&mut archive, ALEX_ENTRY) else {
        return false;
    };

    let (steve_path, alex_path) = vanilla_skin_cache_paths(paths);
    if !fs::read(&steve_path).is_ok_and(|b| b.starts_with(PNG_MAGIC)) {
        let _ = atomic_write_sealed(&steve_path, &steve_bytes);
    }
    if !fs::read(&alex_path).is_ok_and(|b| b.starts_with(PNG_MAGIC)) {
        let _ = atomic_write_sealed(&alex_path, &alex_bytes);
    }
    true
}

#[derive(Deserialize)]
struct LauncherProfilesStub {
    #[serde(default)]
    profiles: BTreeMap<String, LauncherProfileEntryStub>,
}

#[derive(Deserialize)]
struct LauncherProfileEntryStub {
    #[serde(rename = "gameDir")]
    game_dir: Option<String>,
}

pub fn discover_all_local_version_roots(paths: &ResolvedAppPaths) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut roots = Vec::new();
    let mut push_dir = |p: PathBuf| {
        if p.is_dir() {
            let key = p.to_string_lossy().to_ascii_lowercase();
            if seen.insert(key) {
                roots.push(p);
            }
        }
    };

    push_dir(paths.store_dir.join("versions"));
    push_dir(paths.exe_dir.join(".minecraft").join("versions"));
    if let Some(parent) = paths.exe_dir.parent() {
        push_dir(parent.join(".minecraft").join("versions"));
    }

    if let Some(sys_versions) = discover_system_minecraft_versions_dir() {
        if let Some(sys_mc_root) = sys_versions.parent() {
            let profiles_json = sys_mc_root.join("launcher_profiles.json");
            if let Ok(raw) = fs::read_to_string(profiles_json)
                && let Ok(parsed) = serde_json::from_str::<LauncherProfilesStub>(&raw)
            {
                for prof in parsed.profiles.into_values() {
                    if let Some(gd) = prof.game_dir {
                        let trimmed = gd.trim();
                        if !trimmed.is_empty() {
                            push_dir(PathBuf::from(trimmed).join("versions"));
                        }
                    }
                }
            }
        }
        push_dir(sys_versions);
    }

    roots
}

fn try_seed_from_existing_local_jars(paths: &ResolvedAppPaths) -> bool {
    let roots = discover_all_local_version_roots(paths);
    if let Some((_, best_jar)) = find_best_local_client_jar(&roots)
        && let Ok(f) = File::open(&best_jar)
        && let Some(entries) = try_extract_complete_bundle_from_reader(f)
        && seal_visual_cache_bundle(paths, &entries).is_ok()
    {
        return true;
    }

    for root in &roots {
        let Ok(dir_entries) = fs::read_dir(root) else {
            continue;
        };
        for d in dir_entries.flatten() {
            let p = d.path();
            if !p.is_dir() {
                continue;
            }
            let ver = d.file_name().to_string_lossy().to_string();
            let jar = p.join(format!("{ver}.jar"));
            if let Ok(f) = File::open(&jar)
                && let Some(entries) = try_extract_complete_bundle_from_reader(f)
                && seal_visual_cache_bundle(paths, &entries).is_ok()
            {
                return true;
            }
        }
    }
    false
}

pub fn check_visual_bootstrap_status(paths: &ResolvedAppPaths) -> VisualBootstrapStatusDto {
    if is_sealed_visual_cache_intact(paths) {
        return VisualBootstrapStatusDto {
            ready: true,
            source_label: Some("Minecraft 1.21.4".to_string()),
        };
    }
    if try_seed_from_existing_local_jars(paths) {
        return VisualBootstrapStatusDto {
            ready: true,
            source_label: Some("Minecraft 本地原版核心".to_string()),
        };
    }
    VisualBootstrapStatusDto {
        ready: false,
        source_label: None,
    }
}

pub async fn run_visual_bootstrap(
    paths: &ResolvedAppPaths,
    net: &NetClient,
    tasks: &TaskRegistry,
    cache: &VisualAssetCache,
) -> AppResult<VisualBootstrapStatusDto> {
    let _guard = cache.lock_bootstrap().await;

    let paths_probe = paths.clone();
    let fast = tokio::task::spawn_blocking(move || check_visual_bootstrap_status(&paths_probe))
        .await
        .map_err(|e| AppError::Internal(format!("检查基础材质缓存线程异常: {e}")))?;
    if fast.ready {
        let items_probe = super::fallback_items::sealed_fallback_items_path(paths);
        let has_items = tokio::task::spawn_blocking(move || items_probe.is_file())
            .await
            .unwrap_or(false);
        if !has_items {
            super::fallback_items::ensure_official_fallback_items_cache(paths, net, cache).await;
        }
        return Ok(fast);
    }

    let task_node = tasks.create_task(
        "首次启动初始化".to_string(),
        TaskKind::DownloadAssets,
        1,
        V1214_RANGE_TOTAL_BYTES,
    );
    task_node.set_message("正在下载官方界面方块与默认皮肤材质...");

    let candidates: [&str; 2] = match net.mirror_preference() {
        MirrorPreference::OfficialOnly | MirrorPreference::OfficialFirst => {
            [V1214_OFFICIAL_CLIENT_URL, V1214_BMCLAPI_CLIENT_URL]
        }
        MirrorPreference::SmartDomestic => [V1214_BMCLAPI_CLIENT_URL, V1214_OFFICIAL_CLIENT_URL],
    };

    let res = fetch_bundle_from_candidates(
        net.raw_http(),
        &candidates,
        V1214_CD_RANGE,
        V1214_DATA_RANGE,
        Some(EXPECTED_V1214_BUNDLE_SHA256),
        Some(V1214_CLIENT_SHA1),
        Some(&task_node),
    )
    .await;

    match res {
        Ok(entries) => {
            let paths_seal = paths.clone();
            let seal_res = tokio::task::spawn_blocking(move || {
                seal_visual_cache_bundle(&paths_seal, &entries)
            })
            .await
            .map_err(|e| AppError::Internal(format!("写入基础材质归档线程异常: {e}")))?;
            if let Err(err) = seal_res {
                task_node.mark_failed(err.to_string());
                return Err(err);
            }
            super::fallback_items::ensure_official_fallback_items_cache(paths, net, cache).await;
            cache.clear_cached_packs();
            task_node.inc_completed_units();
            task_node.mark_completed("官方界面材质初始化完成");
            Ok(VisualBootstrapStatusDto {
                ready: true,
                source_label: Some("Minecraft 1.21.4".to_string()),
            })
        }
        Err(err) => {
            task_node.mark_failed(err.to_string());
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual_assets::bootstrap::range_zip::compute_canonical_bundle_sha256;
    use crate::visual_assets::procedural_blocks::encode_rgba_png;
    use core_types::{BootstrapConfig, LaunchStorageMode};
    use sha1::{Digest, Sha1};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn make_test_paths(root: &Path) -> ResolvedAppPaths {
        let store = root.join("store");
        let instances = root.join("instances");
        let logs = root.join("logs");
        let backups = root.join("backups");
        for d in [&store, &instances, &logs, &backups] {
            fs::create_dir_all(d).unwrap();
        }
        ResolvedAppPaths {
            mode: LaunchStorageMode::Portable,
            exe_dir: root.to_path_buf(),
            bootstrap_dir: root.to_path_buf(),
            bootstrap_file: root.join("bootstrap.json"),
            data_dir: root.to_path_buf(),
            canonical_data_dir: root.to_path_buf(),
            db_file: root.join("db.sqlite"),
            logs_dir: logs,
            backups_dir: backups,
            store_dir: store,
            instances_dir: instances,
            bootstrap_config: BootstrapConfig::default(),
        }
    }

    struct SyntheticJarFixture {
        jar_bytes: Vec<u8>,
        cd_range: (u64, u64),
        data_range: (u64, u64),
        bundle_sha256: String,
        full_sha1: String,
    }

    fn build_synthetic_complete_jar() -> SyntheticJarFixture {
        let png_16 = encode_rgba_png(16, 16, &[180u8; 16 * 16 * 4]);
        let png_64 = encode_rgba_png(64, 64, &[210u8; 64 * 64 * 4]);
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for &(canonical_id, _) in CANONICAL_VOXEL_BLOCKS {
                let name = format!("assets/minecraft/textures/block/{canonical_id}.png");
                zw.start_file(name, opts).unwrap();
                zw.write_all(&png_16).unwrap();
            }
            zw.start_file(STEVE_ENTRY, opts).unwrap();
            zw.write_all(&png_64).unwrap();
            zw.start_file(ALEX_ENTRY, opts).unwrap();
            zw.write_all(&png_64).unwrap();
            zw.finish().unwrap();
        }
        let jar_bytes = cursor.into_inner();
        let eocd_pos = jar_bytes
            .windows(4)
            .rposition(|w| w == [0x50, 0x4B, 0x05, 0x06])
            .unwrap();
        let cd_size =
            u32::from_le_bytes(jar_bytes[eocd_pos + 12..eocd_pos + 16].try_into().unwrap()) as u64;
        let cd_off =
            u32::from_le_bytes(jar_bytes[eocd_pos + 16..eocd_pos + 20].try_into().unwrap()) as u64;

        let mut sha1 = Sha1::new();
        sha1.update(&jar_bytes);
        let full_sha1 = hex::encode(sha1.finalize());

        let parsed = try_extract_complete_bundle_from_reader(Cursor::new(&jar_bytes)).unwrap();
        let bundle_sha256 = compute_canonical_bundle_sha256(&parsed);

        SyntheticJarFixture {
            jar_bytes,
            cd_range: (cd_off, cd_off + cd_size - 1),
            data_range: (0, cd_off - 1),
            bundle_sha256,
            full_sha1,
        }
    }

    #[tokio::test]
    async fn range_206_and_200_fallback_extract_verify_seal_and_self_heal_on_delete() {
        let SyntheticJarFixture {
            jar_bytes,
            cd_range,
            data_range,
            bundle_sha256,
            full_sha1,
        } = build_synthetic_complete_jar();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let shared_jar = std::sync::Arc::new(jar_bytes);
        let jar_for_srv = shared_jar.clone();

        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let data = jar_for_srv.clone();
                tokio::spawn(async move {
                    let mut req_buf = vec![0u8; 4096];
                    let n = sock.read(&mut req_buf).await.unwrap_or(0);
                    let req_str = String::from_utf8_lossy(&req_buf[..n]);
                    let first_line = req_str.lines().next().unwrap_or("");
                    if first_line.contains("/no-range") {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(&data).await;
                        return;
                    }
                    let range_hdr = req_str
                        .lines()
                        .find(|l| l.to_ascii_lowercase().starts_with("range: bytes="));
                    if let Some(rh) = range_hdr {
                        let spec = rh.split('=').nth(1).unwrap().trim();
                        let (s, e) = spec.split_once('-').unwrap();
                        let start: usize = s.parse().unwrap();
                        let end: usize = e.parse().unwrap();
                        let slice = &data[start..=end];
                        let hdr = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{end}/{}\r\nConnection: close\r\n\r\n",
                            slice.len(),
                            data.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(slice).await;
                    }
                });
            }
        });

        core_net::ensure_rustls_ring_provider();
        let client = reqwest::Client::new();
        let range_url = format!("http://{addr}/range.jar");
        let full_url = format!("http://{addr}/no-range.jar");

        let extracted_206 = fetch_bundle_from_candidates(
            &client,
            &[range_url.as_str()],
            cd_range,
            data_range,
            Some(&bundle_sha256),
            Some(&full_sha1),
            None,
        )
        .await
        .unwrap();
        assert!(has_all_required_entries(&extracted_206));

        let tampered_err = fetch_bundle_from_candidates(
            &client,
            &[range_url.as_str()],
            cd_range,
            data_range,
            Some("0000000000000000000000000000000000000000000000000000000000000000"),
            Some(&full_sha1),
            None,
        )
        .await;
        assert!(tampered_err.is_err());

        let extracted_200 = fetch_bundle_from_candidates(
            &client,
            &[full_url.as_str()],
            cd_range,
            data_range,
            Some(&bundle_sha256),
            Some(&full_sha1),
            None,
        )
        .await
        .unwrap();
        assert_eq!(extracted_200.len(), extracted_206.len());

        let tmp = tempfile::tempdir().unwrap();
        let paths = make_test_paths(tmp.path());
        assert!(!is_sealed_visual_cache_intact(&paths));

        seal_visual_cache_bundle(&paths, &extracted_206).unwrap();
        assert!(is_sealed_visual_cache_intact(&paths));

        let bundle_file = sealed_visual_bundle_path(&paths);
        assert!(fs::metadata(&bundle_file).unwrap().permissions().readonly());

        clear_readonly_if_exists(&bundle_file);
        fs::remove_file(&bundle_file).unwrap();
        assert!(!is_sealed_visual_cache_intact(&paths));

        seal_visual_cache_bundle(&paths, &extracted_206).unwrap();
        assert!(is_sealed_visual_cache_intact(&paths));

        // Verify stale superseded visual cache bundles & leftover tmp files are pruned cleanly
        let cache_dir = bundle_file.parent().unwrap();
        let stale_items = cache_dir.join("official_items_v4.dat");
        let stale_base = cache_dir.join("official_basecamp_v0.dat");
        let stale_tmp = cache_dir.join("official_items_v6.tmp.9999");
        let current_items =
            cache_dir.join(super::super::fallback_items::SEALED_ITEMS_BUNDLE_FILENAME);
        for p in [&stale_items, &stale_base, &stale_tmp, &current_items] {
            fs::write(p, b"stub").unwrap();
            seal_file_readonly(p);
        }
        prune_stale_visual_cache_files(cache_dir);
        assert!(!stale_items.exists());
        assert!(!stale_base.exists());
        assert!(!stale_tmp.exists());
        assert!(current_items.exists());
        assert!(bundle_file.exists());
        clear_readonly_if_exists(&current_items);

        srv.abort();
    }
}
