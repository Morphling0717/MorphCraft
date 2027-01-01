use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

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
pub(super) struct FileQuickStamp {
    pub(super) path: String,
    pub(super) size: u64,
    pub(super) mtime_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct InstallLockReceipt {
    pub(super) mc_version: String,
    pub(super) components_fingerprint: Vec<ComponentFingerprintEntry>,
    pub(super) asset_index_id: Option<String>,
    pub(super) java_arch: String,
    pub(super) verified_at_ms: u64,
    #[serde(default)]
    pub(super) client_jar_stamp: Option<FileQuickStamp>,
    #[serde(default)]
    pub(super) artifact_stamps: Vec<FileQuickStamp>,
    #[serde(default)]
    pub(super) asset_index_stamp: Option<FileQuickStamp>,
    #[serde(default)]
    pub(super) asset_sample_stamps: Vec<FileQuickStamp>,
    #[serde(default)]
    pub(super) legacy_assets_ready: bool,
}

pub(super) struct PreparedAssetQueuePlan {
    pub(super) virtual_assets_dir: Option<PathBuf>,
    pub(super) map_to_resources_dir: Option<PathBuf>,
    pub(super) legacy_objects_to_materialize: Option<(PathBuf, HashMap<String, AssetObjectEntry>)>,
    pub(super) index_file_path: Option<PathBuf>,
    pub(super) sample_object_paths: Vec<PathBuf>,
    pub(super) has_legacy_target: bool,
}

fn normalize_stamp_path_key(path: &Path) -> String {
    let s = dunce::simplified(path).to_string_lossy().to_string();
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        s.to_ascii_lowercase()
    } else {
        s
    }
}

fn compute_file_quick_stamp(path: &Path) -> Option<FileQuickStamp> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Some(FileQuickStamp {
        path: normalize_stamp_path_key(path),
        size: meta.len(),
        mtime_ms,
    })
}

fn disk_file_matches_stamp(path: &Path, expected: &FileQuickStamp) -> bool {
    compute_file_quick_stamp(path)
        .is_some_and(|actual| actual.size == expected.size && actual.mtime_ms == expected.mtime_ms)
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

pub(super) async fn check_warm_client_jar_stamp(
    existing_lock: Option<&InstallLockReceipt>,
    safe_mc: &str,
    current_fp: &[ComponentFingerprintEntry],
    client_jar: &Path,
) -> bool {
    let Some(lock) = existing_lock else {
        return false;
    };
    if lock.mc_version != safe_mc || lock.components_fingerprint != current_fp {
        return false;
    }
    let Some(expected) = lock.client_jar_stamp.clone() else {
        return false;
    };
    let jar_owned = client_jar.to_path_buf();
    tokio::task::spawn_blocking(move || disk_file_matches_stamp(&jar_owned, &expected))
        .await
        .unwrap_or(false)
}

/// Checks all candidate `client.jar` + library/native/legacy-fml JARs against `.install-lock.json`
/// `(size, mtime_ms)` stamps in ONE `spawn_blocking` pass (`~1.2 ms` for 150 JARs).
/// Returns the set of verified paths that can skip SHA-1 re-hashing; any missing or altered file
/// is omitted so `ensure_vanilla_files_ready` automatically SHA-1 verifies and repairs it!
pub(super) async fn filter_verified_warm_artifacts(
    existing_lock: Option<&InstallLockReceipt>,
    warm_lock_matches: bool,
    candidates: Vec<PathBuf>,
) -> HashSet<PathBuf> {
    if !warm_lock_matches || candidates.is_empty() {
        return HashSet::new();
    }
    let Some(lock) = existing_lock else {
        return HashSet::new();
    };
    if lock.artifact_stamps.is_empty() {
        return HashSet::new();
    }
    let stamp_map: HashMap<String, FileQuickStamp> = lock
        .artifact_stamps
        .iter()
        .map(|s| (s.path.clone(), s.clone()))
        .collect();
    tokio::task::spawn_blocking(move || {
        let mut verified = HashSet::with_capacity(candidates.len());
        for path in candidates {
            let key = normalize_stamp_path_key(&path);
            if let Some(exp) = stamp_map.get(&key)
                && disk_file_matches_stamp(&path, exp)
            {
                verified.insert(path);
            }
        }
        verified
    })
    .await
    .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn enqueue_assets_with_warm_lock(
    net: &NetClient,
    assets_dir: &Path,
    game_dir: &Path,
    asset_idx_ref: Option<&AssetIndexRef>,
    existing_lock: Option<&InstallLockReceipt>,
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
            index_file_path: None,
            sample_object_paths: Vec::new(),
            has_legacy_target: false,
        });
    };

    let safe_idx_id = validate_safe_single_segment(&asset_idx_ref.id, "资源索引 ID")?;
    let indexes_dir = assets_dir.join("indexes");
    let idx_file_path = safe_join_under(&indexes_dir, &format!("{safe_idx_id}.json"))?;

    let expected_idx_stamp = existing_lock.and_then(|l| l.asset_index_stamp.clone());
    let idx_file_for_check = idx_file_path.clone();
    let indexes_dir_for_mkdir = indexes_dir.clone();
    let idx_warm_ready = tokio::task::spawn_blocking(move || -> AppResult<bool> {
        fs::create_dir_all(&indexes_dir_for_mkdir)
            .map_err(|e| AppError::io("创建 assets/indexes", e))?;
        Ok(warm_lock_matches
            && expected_idx_stamp
                .as_ref()
                .is_some_and(|st| disk_file_matches_stamp(&idx_file_for_check, st)))
    })
    .await
    .map_err(|e| AppError::Internal(format!("检查资源索引线程异常: {e}")))??;

    if !(idx_warm_ready || (warm_lock_matches && idx_file_path.is_file())) {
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

    let idx_path_owned = idx_file_path.clone();
    let assets_dir_owned = assets_dir.to_path_buf();
    let game_dir_owned = game_dir.to_path_buf();
    let safe_idx_owned = safe_idx_id.to_string();
    let pref = net.mirror_preference();
    let lock_samples = existing_lock
        .filter(|_| warm_lock_matches && idx_warm_ready)
        .map(|l| (l.asset_sample_stamps.clone(), l.legacy_assets_ready));

    let (plan, missing_reqs) = tokio::task::spawn_blocking(
        move || -> AppResult<(PreparedAssetQueuePlan, Vec<DownloadRequest>)> {
            let idx_raw = fs::read_to_string(&idx_path_owned)
                .map_err(|e| AppError::io("读取资源索引 JSON", e))?;
            let idx_parsed: AssetIndexFile = serde_json::from_str(&idx_raw)?;

            let mut virtual_assets_dir = None;
            let mut map_to_resources_dir = None;
            let mut legacy_target_dir = None;
            if idx_parsed.is_virtual {
                let vdir = safe_join_under(&assets_dir_owned.join("virtual"), &safe_idx_owned)?;
                virtual_assets_dir = Some(vdir.clone());
                legacy_target_dir = Some(vdir);
            } else if idx_parsed.map_to_resources {
                let rdir = game_dir_owned.join("resources");
                map_to_resources_dir = Some(rdir.clone());
                legacy_target_dir = Some(rdir);
            }
            let has_legacy_target = legacy_target_dir.is_some();

            // Fast `< 0.5 ms` warm sample check across up to 48 deterministic stride asset objects
            if let Some((ref samples, legacy_ready)) = lock_samples
                && !samples.is_empty()
                && (!has_legacy_target
                    || (legacy_ready && legacy_target_dir.as_ref().is_some_and(|d| d.is_dir())))
                && samples
                    .iter()
                    .all(|st| disk_file_matches_stamp(Path::new(&st.path), st))
            {
                let sample_paths = samples.iter().map(|s| PathBuf::from(&s.path)).collect();
                return Ok((
                    PreparedAssetQueuePlan {
                        virtual_assets_dir,
                        map_to_resources_dir,
                        legacy_objects_to_materialize: None,
                        index_file_path: Some(idx_path_owned),
                        sample_object_paths: sample_paths,
                        has_legacy_target,
                    },
                    Vec::new(),
                ));
            }

            let objects_root = assets_dir_owned.join("objects");
            let mut unique_hashes: Vec<(String, u64)> =
                Vec::with_capacity(idx_parsed.objects.len());
            let mut seen_hashes = HashSet::with_capacity(idx_parsed.objects.len());
            for obj in idx_parsed.objects.values() {
                let clean_hash = obj.hash.trim();
                if clean_hash.len() != 40 || !clean_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    continue;
                }
                let lower = clean_hash.to_ascii_lowercase();
                if seen_hashes.insert(lower.clone()) {
                    unique_hashes.push((lower, obj.size));
                }
            }
            unique_hashes.sort_by(|a, b| a.0.cmp(&b.0));

            let stride = (unique_hashes.len() / 48).max(1);
            let mut sample_paths = Vec::with_capacity(48);
            let mut reqs = Vec::new();
            for (i, (lower_hash, size)) in unique_hashes.iter().enumerate() {
                let prefix = &lower_hash[0..2];
                let dst = objects_root.join(prefix).join(lower_hash);
                if i % stride == 0 && sample_paths.len() < 48 {
                    sample_paths.push(dst.clone());
                }
                if warm_lock_matches
                    && fs::metadata(&dst).is_ok_and(|m| m.is_file() && m.len() == *size)
                {
                    continue;
                }
                let url = format!("https://resources.download.minecraft.net/{prefix}/{lower_hash}");
                reqs.push(DownloadRequest::from_official(
                    &url,
                    pref,
                    dst,
                    Some(ExpectedHash::Sha1(lower_hash.clone())),
                    Some(*size),
                ));
            }

            let legacy_objects_to_materialize =
                legacy_target_dir.map(|dir| (dir, idx_parsed.objects));

            Ok((
                PreparedAssetQueuePlan {
                    virtual_assets_dir,
                    map_to_resources_dir,
                    legacy_objects_to_materialize,
                    index_file_path: Some(idx_path_owned),
                    sample_object_paths: sample_paths,
                    has_legacy_target,
                },
                reqs,
            ))
        },
    )
    .await
    .map_err(|e| AppError::Internal(format!("扫描资源对象索引线程异常: {e}")))??;

    for req in missing_reqs {
        if queued_dests.insert(req.destination.clone()) {
            download_queue.push(req);
        }
    }

    Ok(plan)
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

pub(super) async fn read_install_lock_async(path: PathBuf) -> Option<InstallLockReceipt> {
    tokio::task::spawn_blocking(move || {
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    })
    .await
    .ok()
    .flatten()
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn write_install_lock_with_stamps(
    lock_path: PathBuf,
    mc_version: String,
    components_fingerprint: Vec<ComponentFingerprintEntry>,
    asset_index_id: Option<String>,
    java_arch: String,
    client_jar: PathBuf,
    tracked_artifacts: Vec<PathBuf>,
    asset_index_file: Option<PathBuf>,
    asset_sample_paths: Vec<PathBuf>,
    legacy_assets_ready: bool,
) -> AppResult<()> {
    tokio::task::spawn_blocking(move || -> AppResult<()> {
        let client_jar_stamp = compute_file_quick_stamp(&client_jar);
        let mut seen = HashSet::with_capacity(tracked_artifacts.len() + 1);
        let mut artifact_stamps = Vec::with_capacity(tracked_artifacts.len() + 1);
        for p in std::iter::once(&client_jar).chain(tracked_artifacts.iter()) {
            if let Some(st) = compute_file_quick_stamp(p)
                && seen.insert(st.path.clone())
            {
                artifact_stamps.push(st);
            }
        }
        let asset_index_stamp = asset_index_file
            .as_deref()
            .and_then(compute_file_quick_stamp);
        let mut asset_sample_stamps = Vec::with_capacity(asset_sample_paths.len());
        for sp in asset_sample_paths {
            if let Some(mut st) = compute_file_quick_stamp(&sp) {
                st.path = dunce::simplified(&sp).to_string_lossy().to_string();
                asset_sample_stamps.push(st);
            }
        }

        let receipt = InstallLockReceipt {
            mc_version,
            components_fingerprint,
            asset_index_id,
            java_arch,
            verified_at_ms: unix_timestamp_ms(),
            client_jar_stamp,
            artifact_stamps,
            asset_index_stamp,
            asset_sample_stamps,
            legacy_assets_ready,
        };
        let tmp = lock_path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(&receipt)?;
        fs::write(&tmp, bytes).map_err(|e| AppError::io("写入 .install-lock.json", e))?;
        fs::rename(&tmp, &lock_path).map_err(|e| AppError::io("提交 .install-lock.json", e))?;
        Ok(())
    })
    .await
    .map_err(|e| AppError::Internal(format!("保存安装指纹锁线程异常: {e}")))?
}
