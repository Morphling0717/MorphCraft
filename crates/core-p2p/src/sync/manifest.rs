//! Zero-Trust `RoomSyncManifest` schema (no `vmOptions`, no `mcOptions`, no Hooks, no remote URLs),
//! deterministic fingerprint hashing, and Host-side manifest builder.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use core_db::Database;
use core_modplatform::instance_game_dir;
use core_storage::{blob_path_for_sha256, compute_file_hashes_streaming, sync_instance_content};
use core_types::{AppError, AppResult, ResolvedAppPaths};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tracing::debug;

use crate::sync::sandbox::{
    MAX_MANIFEST_FILES, MAX_SINGLE_FILE_BYTES, MAX_TOTAL_SYNC_BYTES,
    assert_no_case_insensitive_or_prefix_collisions, is_symlink_or_reparse_point,
    validate_hex_digest, validate_p2p_sync_relative_path,
};

pub const ROOM_MANIFEST_SCHEMA_VERSION: u32 = 1;

const HOST_SCAN_CONFIG_DIRS: &[&str] = &[
    "config",
    "defaultconfigs",
    "kubejs",
    "scripts",
    "patchouli_books",
    "tacz",
    "shaderpacks",
];

/// Safe component descriptor (strictly excludes custom patch JSON, JVM flags, and hooks).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomComponentSpec {
    pub uid: String,
    pub version: String,
    pub enabled: bool,
}

/// Safe file entry (strictly excludes any remote HTTP URL — Guest resolves public mirrors independently).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomSyncFileEntry {
    pub relative_path: String,
    pub sha256: String,
    pub sha1: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub murmur2_fingerprint: Option<u32>,
    pub file_size: u64,
    pub is_cas_domain: bool,
}

/// Host room environment manifest transmitted over `morphcraft:room_manifest_v1`.
///
/// Gate 1 guarantee: This struct physically has NO `vmOptions`, NO `mcOptions`, NO hooks,
/// and NO arbitrary external URLs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomSyncManifest {
    pub schema_version: u32,
    pub instance_name: String,
    pub mc_version: String,
    pub primary_loader: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_loader_version: Option<String>,
    pub components: Vec<RoomComponentSpec>,
    pub files: Vec<RoomSyncFileEntry>,
    pub fingerprint_sha256: String,
}

/// Computes the deterministic room fingerprint SHA-256 over MC version, components, and files.
pub fn compute_manifest_fingerprint(
    mc_version: &str,
    primary_loader: &str,
    primary_loader_version: Option<&str>,
    components: &[RoomComponentSpec],
    files: &[RoomSyncFileEntry],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"morphcraft-room-manifest-v1\n");
    hasher.update(mc_version.as_bytes());
    hasher.update(b"\n");
    hasher.update(primary_loader.as_bytes());
    hasher.update(b"\n");
    hasher.update(primary_loader_version.unwrap_or_default().as_bytes());
    hasher.update(b"\n--components--\n");

    let mut comps_sorted = components.to_vec();
    comps_sorted.sort_by(|a, b| a.uid.cmp(&b.uid).then_with(|| a.version.cmp(&b.version)));
    for c in comps_sorted {
        hasher.update(c.uid.as_bytes());
        hasher.update(b"=");
        hasher.update(c.version.as_bytes());
        hasher.update(if c.enabled { b":1\n" } else { b":0\n" });
    }

    hasher.update(b"--files--\n");
    let mut files_sorted = files.to_vec();
    files_sorted.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    for f in files_sorted {
        hasher.update(f.relative_path.as_bytes());
        hasher.update(b"|");
        hasher.update(f.sha256.to_ascii_lowercase().as_bytes());
        hasher.update(b"|");
        hasher.update(f.file_size.to_string().as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

/// Validates a received `RoomSyncManifest` against Iron Gates 1, 2, and 3.
pub fn validate_room_manifest(manifest: &RoomSyncManifest) -> AppResult<()> {
    if manifest.schema_version != ROOM_MANIFEST_SCHEMA_VERSION {
        return Err(AppError::Validation(format!(
            "不支持的房间同步清单版本（v{}），请升级 MorphCraft 后重试。",
            manifest.schema_version
        )));
    }
    if manifest.mc_version.trim().is_empty() || manifest.mc_version.len() > 64 {
        return Err(AppError::Validation(
            "房间清单缺少有效的 Minecraft 版本号。".to_string(),
        ));
    }
    if manifest.files.len() > MAX_MANIFEST_FILES {
        return Err(AppError::Validation(format!(
            "安全沙箱拦截：房间同步文件数 ({}) 超出上限 {MAX_MANIFEST_FILES}。",
            manifest.files.len()
        )));
    }

    validate_hex_digest("房间环境指纹", &manifest.fingerprint_sha256, 64)?;

    let mut total_bytes = 0u64;
    for entry in &manifest.files {
        let domain = validate_p2p_sync_relative_path(&entry.relative_path)?;
        if entry.is_cas_domain != domain.is_cas() {
            return Err(AppError::Validation(format!(
                "安全沙箱拦截：文件域声明与路径不匹配（{}）。",
                entry.relative_path
            )));
        }
        validate_hex_digest(
            &format!("{} SHA-256", entry.relative_path),
            &entry.sha256,
            64,
        )?;
        validate_hex_digest(&format!("{} SHA-1", entry.relative_path), &entry.sha1, 40)?;

        if entry.file_size > MAX_SINGLE_FILE_BYTES {
            return Err(AppError::Validation(format!(
                "安全沙箱拦截：文件 {} 体积超出单文件 256 MiB 上限。",
                entry.relative_path
            )));
        }
        total_bytes = total_bytes.saturating_add(entry.file_size);
        if total_bytes > MAX_TOTAL_SYNC_BYTES {
            return Err(AppError::Validation(
                "安全沙箱拦截：房间同步总体积超出 8 GiB 上限。".to_string(),
            ));
        }
    }

    assert_no_case_insensitive_or_prefix_collisions(
        manifest.files.iter().map(|f| f.relative_path.as_str()),
    )?;

    let expected_fp = compute_manifest_fingerprint(
        &manifest.mc_version,
        &manifest.primary_loader,
        manifest.primary_loader_version.as_deref(),
        &manifest.components,
        &manifest.files,
    );
    if !expected_fp.eq_ignore_ascii_case(&manifest.fingerprint_sha256) {
        return Err(AppError::Validation(
            "安全沙箱拦截：房间清单指纹校验不匹配（清单可能被篡改）。".to_string(),
        ));
    }

    Ok(())
}

/// Host-side manifest + read-only disk allowlist builder for a chosen instance.
pub async fn build_host_room_manifest(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
) -> AppResult<(RoomSyncManifest, HashMap<String, (PathBuf, u64)>, PathBuf)> {
    let instance = db
        .get_instance(instance_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("找不到要分享的版本：{instance_id}")))?;
    let game_dir = instance_game_dir(&instance, paths);
    let components_raw = db.list_instance_components(instance_id).await?;

    // Sync CAS-managed directories so newly dropped mods/packs are reflected accurately.
    let _ = sync_instance_content(db, paths, instance_id, &game_dir, false).await;

    let joined_cas = db.list_instance_files_with_blobs(instance_id, None).await?;
    let mut files: Vec<RoomSyncFileEntry> = Vec::new();
    let mut allowlist: HashMap<String, (PathBuf, u64)> = HashMap::new();

    for row in joined_cas {
        if !row.file.enabled {
            continue;
        }
        let rel = row.file.relative_path.replace('\\', "/");
        let Ok(domain) = validate_p2p_sync_relative_path(&rel) else {
            continue;
        };
        if !domain.is_cas() {
            continue;
        }
        let blob_path = blob_path_for_sha256(&paths.store_dir, &row.blob.sha256);
        let disk_path = if blob_path.is_file() {
            blob_path
        } else {
            let inst_path = game_dir.join(&rel);
            if !inst_path.is_file() {
                continue;
            }
            inst_path
        };
        let file_size = row.blob.file_size.max(0) as u64;
        if file_size > MAX_SINGLE_FILE_BYTES {
            continue;
        }

        allowlist.insert(rel.clone(), (disk_path, file_size));
        files.push(RoomSyncFileEntry {
            relative_path: rel,
            sha256: row.blob.sha256.to_ascii_lowercase(),
            sha1: row.blob.sha1.to_ascii_lowercase(),
            murmur2_fingerprint: row
                .blob
                .murmur2_fingerprint
                .and_then(|v| u32::try_from(v).ok()),
            file_size,
            is_cas_domain: true,
        });
    }

    // Walk allowed non-CAS configuration directories in a blocking worker.
    let game_dir_bg = game_dir.clone();
    let existing_keys: std::collections::HashSet<String> =
        allowlist.keys().map(|k| k.to_ascii_lowercase()).collect();
    let scanned_configs =
        tokio::task::spawn_blocking(move || scan_host_config_files(&game_dir_bg, &existing_keys))
            .await
            .map_err(|e| AppError::Internal(format!("扫描房主配置文件线程异常: {e}")))??;

    for (entry, abs_path) in scanned_configs {
        if files.len() >= MAX_MANIFEST_FILES {
            break;
        }
        allowlist.insert(entry.relative_path.clone(), (abs_path, entry.file_size));
        files.push(entry);
    }

    files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    let components: Vec<RoomComponentSpec> = components_raw
        .into_iter()
        .map(|c| RoomComponentSpec {
            uid: c.component_uid,
            version: c.version,
            enabled: c.enabled,
        })
        .collect();

    let fingerprint_sha256 = compute_manifest_fingerprint(
        &instance.mc_version,
        &instance.primary_loader,
        instance.primary_loader_version.as_deref(),
        &components,
        &files,
    );

    let manifest = RoomSyncManifest {
        schema_version: ROOM_MANIFEST_SCHEMA_VERSION,
        instance_name: instance.name,
        mc_version: instance.mc_version,
        primary_loader: instance.primary_loader,
        primary_loader_version: instance.primary_loader_version,
        components,
        files,
        fingerprint_sha256,
    };

    validate_room_manifest(&manifest)?;
    Ok((manifest, allowlist, game_dir))
}

fn scan_host_config_files(
    game_dir: &Path,
    existing_lower: &std::collections::HashSet<String>,
) -> AppResult<Vec<(RoomSyncFileEntry, PathBuf)>> {
    let mut out = Vec::new();
    let mut seen_lower = existing_lower.clone();

    for &top_dir in HOST_SCAN_CONFIG_DIRS {
        let root = game_dir.join(top_dir);
        if !root.is_dir() || is_symlink_or_reparse_point(&root).unwrap_or(true) {
            continue;
        }
        walk_dir_safe(game_dir, &root, &mut seen_lower, &mut out);
    }
    Ok(out)
}

fn walk_dir_safe(
    game_dir: &Path,
    dir: &Path,
    seen_lower: &mut std::collections::HashSet<String>,
    out: &mut Vec<(RoomSyncFileEntry, PathBuf)>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry_res in entries {
        let Ok(entry) = entry_res else {
            continue;
        };
        let path = entry.path();
        if is_symlink_or_reparse_point(&path).unwrap_or(true) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            walk_dir_safe(game_dir, &path, seen_lower, out);
            continue;
        }
        if !meta.is_file() || meta.len() > MAX_SINGLE_FILE_BYTES {
            continue;
        }
        let Ok(rel_os) = path.strip_prefix(game_dir) else {
            continue;
        };
        let rel = rel_os.to_string_lossy().replace('\\', "/");
        let Ok(domain) = validate_p2p_sync_relative_path(&rel) else {
            continue;
        };
        if domain.is_cas() {
            continue;
        }
        let lower = rel.to_ascii_lowercase();
        if !seen_lower.insert(lower) {
            continue;
        }
        match compute_file_hashes_streaming(&path) {
            Ok(hashes) => {
                out.push((
                    RoomSyncFileEntry {
                        relative_path: rel,
                        sha256: hashes.sha256.to_ascii_lowercase(),
                        sha1: hashes.sha1.to_ascii_lowercase(),
                        murmur2_fingerprint: None,
                        file_size: hashes.file_size,
                        is_cas_domain: false,
                    },
                    path,
                ));
            }
            Err(err) => {
                debug!(path = %path.display(), error = %err, "Skipping unreadable host config file");
            }
        }
    }
}
