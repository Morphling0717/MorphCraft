use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use core_db::{Database, InstanceComponentRow};
use core_installer::{
    LoaderKind, ModdedInstanceSpec, PRIORITY_LITELOADER, PRIORITY_LOADER, PRIORITY_MC,
    PRIORITY_OPTIFINE, UID_FABRIC, UID_FORGE, UID_LITELOADER, UID_MINECRAFT, UID_NEOFORGE,
    UID_OPTIFINE, UID_QUILT,
};
use core_storage::{
    ParsedBlobMetadata, ingest_file_into_cas_with_provenance_and_pin, parse_archive_metadata,
    unlink_cas_entry,
};
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use super::P2pChunkFetcher;
use crate::scaffolding::{BlobChunkRequest, MAX_BLOB_CHUNK_BYTES};
use crate::sync::manifest::{RoomSyncFileEntry, RoomSyncManifest};
use crate::sync::sandbox::validate_p2p_sync_relative_path;

pub(super) fn unlink_case_variant_siblings_in_dir(dst: &Path) {
    let Some(parent) = dst.parent() else {
        return;
    };
    let Some(target_name) = dst.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let existing_name = entry.file_name();
        let Some(existing_str) = existing_name.to_str() else {
            continue;
        };
        if existing_str.eq_ignore_ascii_case(target_name) && existing_str != target_name {
            let _ = unlink_cas_entry(&entry.path(), None);
        }
    }
}

pub(super) fn prune_unlisted_script_files(
    game_dir: &Path,
    desired_non_cas_lower: &HashSet<String>,
) {
    fn walk(root: &Path, dir: &Path, desired: &HashSet<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                walk(root, &p, desired);
                let _ = fs::remove_dir(&p);
            } else if meta.is_file()
                && let Ok(rel) = p.strip_prefix(root)
            {
                let rel_norm = rel.to_string_lossy().replace('\\', "/");
                if !desired.contains(&rel_norm.to_ascii_lowercase()) {
                    let _ = unlink_cas_entry(&p, None);
                }
            }
        }
    }

    for sub in ["kubejs", "scripts"] {
        let sub_dir = game_dir.join(sub);
        if sub_dir.is_dir() {
            walk(game_dir, &sub_dir, desired_non_cas_lower);
        }
    }
}

pub(super) async fn fetch_file_via_p2p_chunks(
    fetcher: &dyn P2pChunkFetcher,
    entry: &RoomSyncFileEntry,
    staged_path: &Path,
    task: Option<&TaskNode>,
) -> AppResult<()> {
    let mut offset = fs::metadata(staged_path).map(|m| m.len()).unwrap_or(0);
    if offset > entry.file_size {
        let _ = fs::remove_file(staged_path);
        offset = 0;
    }

    let mut file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .read(true)
        .open(staged_path)
        .map_err(|e| AppError::io("打开联机暂存分块文件", e))?;

    let mut hasher = Sha256::new();
    if offset > 0 {
        file.seek(SeekFrom::Start(0))
            .map_err(|e| AppError::io("读取已缓存联机分块前缀", e))?;
        let mut buf = [0u8; 64 * 1024];
        let mut hashed_prefix = 0u64;
        while hashed_prefix < offset {
            let to_read = ((offset - hashed_prefix) as usize).min(buf.len());
            let n = file
                .read(&mut buf[..to_read])
                .map_err(|e| AppError::io("读取联机暂存分块前缀", e))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            hashed_prefix += n as u64;
        }
        offset = hashed_prefix;
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| AppError::io("定位联机暂存文件偏移", e))?;

    while offset < entry.file_size {
        if let Some(t) = task {
            t.checkpoint().await?;
        }
        let want = (entry.file_size - offset).min(u64::from(MAX_BLOB_CHUNK_BYTES)) as u32;
        let chunk = fetcher
            .fetch_chunk(BlobChunkRequest {
                relative_path: entry.relative_path.clone(),
                offset,
                max_bytes: want,
            })
            .await?;
        if chunk.is_empty() {
            return Err(AppError::Network {
                context: format!("房主提前中断文件传输：{}", entry.relative_path),
                detail: format!("received {offset}/{} bytes", entry.file_size),
            });
        }
        if chunk.len() as u64 > entry.file_size - offset {
            return Err(AppError::Validation(format!(
                "安全沙箱拦截：房主发送的分块超出声明大小（{}）。",
                entry.relative_path
            )));
        }
        hasher.update(&chunk);
        file.write_all(&chunk)
            .map_err(|e| AppError::io("写入联机分块数据", e))?;
        offset += chunk.len() as u64;
    }
    file.sync_data()
        .map_err(|e| AppError::io("落盘联机分块文件", e))?;
    drop(file);

    let actual_sha256 = hex::encode(hasher.finalize());
    if offset != entry.file_size || !actual_sha256.eq_ignore_ascii_case(&entry.sha256) {
        let _ = fs::remove_file(staged_path);
        return Err(AppError::Validation(format!(
            "安全沙箱拦截：文件 {} 的 SHA-256 校验不匹配，已自动丢弃（期望 {}，实际 {}）。",
            entry.relative_path, entry.sha256, actual_sha256
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn ingest_staged_cas_file(
    db: &Database,
    paths: &ResolvedAppPaths,
    staged_path: &Path,
    entry: &RoomSyncFileEntry,
    upstream_source: &str,
    upstream_project_id: Option<&str>,
    upstream_file_id: Option<&str>,
    pin_job_id: Option<&str>,
) -> AppResult<()> {
    let domain = validate_p2p_sync_relative_path(&entry.relative_path)?;
    let staged_owned = staged_path.to_path_buf();
    let filename_hint = Path::new(&entry.relative_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&entry.relative_path)
        .to_string();
    let parsed = tokio::task::spawn_blocking(move || {
        let mut meta = parse_archive_metadata(&staged_owned, &filename_hint)
            .map(|(_, m)| m)
            .unwrap_or_default();
        if meta.resource_type.is_empty() || meta.resource_type == "unknown" {
            meta.resource_type = domain.cas_resource_type().to_string();
        }
        meta
    })
    .await
    .unwrap_or_else(|_| ParsedBlobMetadata {
        resource_type: domain.cas_resource_type().to_string(),
        ..ParsedBlobMetadata::default()
    });

    let (blob, _) = ingest_file_into_cas_with_provenance_and_pin(
        db,
        paths,
        staged_path,
        parsed,
        upstream_source,
        upstream_project_id,
        upstream_file_id,
        pin_job_id,
    )
    .await?;

    if !blob.sha256.eq_ignore_ascii_case(&entry.sha256) {
        return Err(AppError::Validation(format!(
            "入库 CAS 校验不匹配：{}",
            entry.relative_path
        )));
    }
    Ok(())
}

pub(super) fn atomic_replace_config_file(staged: &Path, dst: &Path) -> AppResult<()> {
    let parent = dst
        .parent()
        .ok_or_else(|| AppError::Internal("配置文件缺少父目录".to_string()))?;
    let tmp_in_dir = parent.join(format!(".mc_p2p_{}.tmp", Uuid::now_v7().simple()));
    fs::copy(staged, &tmp_in_dir).map_err(|e| AppError::io("复制暂存配置文件", e))?;
    if fs::symlink_metadata(dst).is_ok() {
        let _ = unlink_cas_entry(dst, None);
    }
    if let Err(err) = fs::rename(&tmp_in_dir, dst) {
        let _ = fs::remove_file(&tmp_in_dir);
        return Err(AppError::io(format!("替换配置文件 {}", dst.display()), err));
    }
    Ok(())
}

pub(super) async fn allocate_unique_instance_name(db: &Database, base: &str) -> AppResult<String> {
    let existing = db.list_instances().await?;
    let names: HashSet<String> = existing
        .into_iter()
        .map(|i| i.name.to_ascii_lowercase())
        .collect();
    if !names.contains(&base.to_ascii_lowercase()) {
        return Ok(base.to_string());
    }
    for idx in 2..=99u32 {
        let cand = format!("{base} #{idx}");
        if !names.contains(&cand.to_ascii_lowercase()) {
            return Ok(cand);
        }
    }
    Ok(format!(
        "{base} {}",
        &Uuid::now_v7().simple().to_string()[..6]
    ))
}

pub(super) fn build_modded_spec_from_manifest(
    name: &str,
    manifest: &RoomSyncManifest,
) -> ModdedInstanceSpec {
    let primary_loader = match manifest.primary_loader.to_ascii_lowercase().as_str() {
        "fabric" => LoaderKind::Fabric,
        "quilt" => LoaderKind::Quilt,
        "forge" => LoaderKind::Forge,
        "neoforge" => LoaderKind::NeoForge,
        "optifine" => LoaderKind::OptiFine,
        "liteloader" => LoaderKind::LiteLoader,
        _ => LoaderKind::Vanilla,
    };
    let optifine_version = manifest
        .components
        .iter()
        .find(|c| c.enabled && c.uid == UID_OPTIFINE)
        .map(|c| c.version.clone());
    let liteloader_version = manifest
        .components
        .iter()
        .find(|c| c.enabled && c.uid == UID_LITELOADER)
        .map(|c| c.version.clone());
    let primary_version =
        manifest
            .primary_loader_version
            .clone()
            .or_else(|| match primary_loader {
                LoaderKind::OptiFine => optifine_version.clone(),
                LoaderKind::LiteLoader => liteloader_version.clone(),
                _ => None,
            });

    ModdedInstanceSpec {
        name: name.to_string(),
        mc_version: manifest.mc_version.clone(),
        primary_loader,
        primary_version,
        optifine_version,
        liteloader_version,
    }
}

pub(super) fn build_component_rows_from_manifest(
    instance_id: &str,
    manifest: &RoomSyncManifest,
) -> Vec<InstanceComponentRow> {
    manifest
        .components
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            matches!(
                c.uid.as_str(),
                UID_MINECRAFT
                    | UID_FABRIC
                    | UID_QUILT
                    | UID_FORGE
                    | UID_NEOFORGE
                    | UID_OPTIFINE
                    | UID_LITELOADER
            )
        })
        .map(|(idx, c)| {
            let (name, priority, important) = match c.uid.as_str() {
                UID_MINECRAFT => ("Minecraft", PRIORITY_MC, true),
                UID_OPTIFINE => ("OptiFine", PRIORITY_OPTIFINE, false),
                UID_FABRIC => ("Fabric Loader", PRIORITY_LOADER, true),
                UID_QUILT => ("Quilt Loader", PRIORITY_LOADER, true),
                UID_FORGE => ("Forge", PRIORITY_LOADER, true),
                UID_NEOFORGE => ("NeoForge", PRIORITY_LOADER, true),
                UID_LITELOADER => ("LiteLoader", PRIORITY_LITELOADER, false),
                _ => ("Component", PRIORITY_LITELOADER + 1000 + idx as i64, false),
            };
            InstanceComponentRow {
                instance_id: instance_id.to_string(),
                component_uid: c.uid.clone(),
                component_name: name.to_string(),
                version: c.version.clone(),
                priority_order: priority,
                important,
                dependency_only: false,
                enabled: c.enabled,
                custom_patch_json: None,
            }
        })
        .collect()
}
