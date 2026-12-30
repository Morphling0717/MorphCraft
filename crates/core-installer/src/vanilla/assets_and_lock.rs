use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_db::InstanceComponentRow;
use core_java::safe_join_under;
use core_net::{DownloadRequest, ExpectedHash, NetClient};
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskNode, unix_timestamp_ms};
use serde::{Deserialize, Serialize};
use sha1::{Digest as _, Sha1};

use crate::version_json::AssetIndexRef;

use super::{non_empty_sha1, validate_safe_single_segment};

#[derive(Debug, Deserialize)]
pub(super) struct AssetIndexFile {
    pub(super) objects: HashMap<String, AssetObjectEntry>,
    #[serde(default, rename = "virtual")]
    pub(super) is_virtual: bool,
    #[serde(default)]
    pub(super) map_to_resources: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct AssetObjectEntry {
    pub(super) hash: String,
    pub(super) size: u64,
}

pub(super) type ComponentFingerprintEntry = (String, String, i64, bool, String);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct InstallLockReceipt {
    pub(super) mc_version: String,
    pub(super) components_fingerprint: Vec<ComponentFingerprintEntry>,
    pub(super) asset_index_id: Option<String>,
    pub(super) java_arch: String,
    pub(super) verified_at_ms: u64,
}

pub(super) struct PreparedAssetQueuePlan {
    pub(super) virtual_assets_dir: Option<PathBuf>,
    pub(super) map_to_resources_dir: Option<PathBuf>,
    pub(super) legacy_objects_to_materialize: Option<(PathBuf, HashMap<String, AssetObjectEntry>)>,
}

/// Invalidates `<instances_dir>/<instance_id>/.install-lock.json` whenever component stacks,
/// L3 custom patches, modpack updates, or crash self-healing actions modify the instance.
pub fn invalidate_instance_install_lock(paths: &ResolvedAppPaths, instance_id: &str) {
    let Ok(safe_id) = validate_safe_single_segment(instance_id, "实例 ID") else {
        return;
    };
    if let Ok(inst_root) = safe_join_under(&paths.instances_dir, safe_id) {
        let _ = fs::remove_file(inst_root.join(".install-lock.json"));
    }
}

pub(super) fn compute_components_lock_fingerprint(
    rows: &[InstanceComponentRow],
) -> Vec<ComponentFingerprintEntry> {
    rows.iter()
        .map(|c| {
            let patch_digest = c
                .custom_patch_json
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| hex::encode(Sha1::digest(s.as_bytes())))
                .unwrap_or_default();
            (
                c.component_uid.clone(),
                c.version.clone(),
                c.priority_order,
                c.enabled,
                patch_digest,
            )
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn enqueue_assets_with_warm_lock(
    net: &NetClient,
    assets_dir: &Path,
    game_dir: &Path,
    asset_idx_ref: Option<&AssetIndexRef>,
    warm_lock_matches: bool,
    queued_dests: &mut HashSet<PathBuf>,
    download_queue: &mut Vec<DownloadRequest>,
    task_node: Option<&Arc<TaskNode>>,
) -> AppResult<PreparedAssetQueuePlan> {
    let Some(asset_idx_ref) = asset_idx_ref else {
        return Ok(PreparedAssetQueuePlan {
            virtual_assets_dir: None,
            map_to_resources_dir: None,
            legacy_objects_to_materialize: None,
        });
    };

    let safe_idx_id = validate_safe_single_segment(&asset_idx_ref.id, "资源索引 ID")?;
    let indexes_dir = assets_dir.join("indexes");
    fs::create_dir_all(&indexes_dir).map_err(|e| AppError::io("创建 assets/indexes", e))?;
    let idx_file_path = safe_join_under(&indexes_dir, &format!("{safe_idx_id}.json"))?;

    if !(warm_lock_matches && idx_file_path.is_file()) {
        let idx_req = DownloadRequest::from_official(
            &asset_idx_ref.url,
            net.mirror_preference(),
            idx_file_path.clone(),
            non_empty_sha1(Some(&asset_idx_ref.sha1)),
            Some(asset_idx_ref.size),
        );
        net.download_file(&idx_req, task_node.map(|n| (n.as_ref(), None)))
            .await?;
    }

    let idx_raw =
        fs::read_to_string(&idx_file_path).map_err(|e| AppError::io("读取资源索引 JSON", e))?;
    let idx_parsed: AssetIndexFile = serde_json::from_str(&idx_raw)?;

    let objects_root = assets_dir.join("objects");
    let mut seen_hashes = HashSet::with_capacity(idx_parsed.objects.len());
    for obj in idx_parsed.objects.values() {
        let clean_hash = obj.hash.trim();
        if clean_hash.len() != 40
            || !clean_hash.bytes().all(|b| b.is_ascii_hexdigit())
            || !seen_hashes.insert(clean_hash.to_ascii_lowercase())
        {
            continue;
        }
        let lower_hash = clean_hash.to_ascii_lowercase();
        let prefix = &lower_hash[0..2];
        let dst = objects_root.join(prefix).join(&lower_hash);
        if warm_lock_matches && fs::metadata(&dst).is_ok_and(|m| m.is_file() && m.len() == obj.size)
        {
            continue;
        }
        let url = format!("https://resources.download.minecraft.net/{prefix}/{lower_hash}");
        if queued_dests.insert(dst.clone()) {
            download_queue.push(DownloadRequest::from_official(
                &url,
                net.mirror_preference(),
                dst,
                Some(ExpectedHash::Sha1(lower_hash)),
                Some(obj.size),
            ));
        }
    }

    let mut virtual_assets_dir = None;
    let mut map_to_resources_dir = None;
    let mut legacy_objects_to_materialize = None;

    if idx_parsed.is_virtual {
        let vdir = safe_join_under(&assets_dir.join("virtual"), safe_idx_id)?;
        virtual_assets_dir = Some(vdir.clone());
        legacy_objects_to_materialize = Some((vdir, idx_parsed.objects));
    } else if idx_parsed.map_to_resources {
        let rdir = game_dir.join("resources");
        map_to_resources_dir = Some(rdir.clone());
        legacy_objects_to_materialize = Some((rdir, idx_parsed.objects));
    }

    Ok(PreparedAssetQueuePlan {
        virtual_assets_dir,
        map_to_resources_dir,
        legacy_objects_to_materialize,
    })
}

pub(super) async fn materialize_legacy_assets(
    assets_dir: &Path,
    legacy_plan: Option<(PathBuf, HashMap<String, AssetObjectEntry>)>,
) -> AppResult<()> {
    let Some((target_root, objects)) = legacy_plan else {
        return Ok(());
    };
    let objects_root = assets_dir.join("objects");
    tokio::task::spawn_blocking(move || -> AppResult<()> {
        fs::create_dir_all(&target_root).map_err(|e| AppError::io("创建远古虚拟资源目录", e))?;
        for (rel_path, entry) in objects {
            let clean_hash = entry.hash.trim().to_ascii_lowercase();
            if clean_hash.len() != 40 || !clean_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let src = objects_root.join(&clean_hash[0..2]).join(&clean_hash);
            let dst = safe_join_under(&target_root, &rel_path)?;
            if dst.is_file() || !src.is_file() {
                continue;
            }
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|e| AppError::io("创建虚拟资源子目录", e))?;
            }
            if fs::hard_link(&src, &dst).is_err() {
                fs::copy(&src, &dst)
                    .map_err(|e| AppError::io(format!("物化远古资源 {}", dst.display()), e))?;
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| AppError::Internal(format!("物化远古资源线程异常: {e}")))?
}

pub(super) fn read_install_lock(path: &Path) -> Option<InstallLockReceipt> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub(super) fn write_install_lock(
    path: &Path,
    mc_version: &str,
    components_fingerprint: Vec<ComponentFingerprintEntry>,
    asset_index_id: Option<String>,
    java_arch: &str,
) -> AppResult<()> {
    let receipt = InstallLockReceipt {
        mc_version: mc_version.to_string(),
        components_fingerprint,
        asset_index_id,
        java_arch: java_arch.to_string(),
        verified_at_ms: unix_timestamp_ms(),
    };
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(&receipt)?;
    fs::write(&tmp, bytes).map_err(|e| AppError::io("写入 .install-lock.json", e))?;
    fs::rename(&tmp, path).map_err(|e| AppError::io("提交 .install-lock.json", e))?;
    Ok(())
}
