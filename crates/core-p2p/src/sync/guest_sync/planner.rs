use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use core_db::{Database, InstanceRow};
use core_modplatform::{CurseForgeClient, ModrinthClient, instance_game_dir};
use core_net::NetClient;
use core_storage::{blob_path_for_sha256, compute_file_hashes_streaming, hold_cas_gc_read_guard};
use core_types::{AppResult, ResolvedAppPaths, SafeJsUint};

use super::{P2pSyncPreviewDto, UnverifiedCustomJarDto};
use crate::sync::manifest::{RoomSyncFileEntry, RoomSyncManifest, validate_room_manifest};

#[derive(Debug, Clone)]
pub(super) struct ResolvedPublicDownload {
    pub(super) url: String,
    pub(super) source: &'static str,
    pub(super) project_id: Option<String>,
    pub(super) file_id: Option<String>,
}

pub(super) struct SyncResolutionPlan {
    pub(super) cas_hits: Vec<RoomSyncFileEntry>,
    pub(super) public_downloads: Vec<(RoomSyncFileEntry, ResolvedPublicDownload)>,
    pub(super) p2p_cas_files: Vec<RoomSyncFileEntry>,
    pub(super) p2p_config_files: Vec<RoomSyncFileEntry>,
    pub(super) unchanged_configs: u32,
    pub(super) unverified_custom_jars: Vec<UnverifiedCustomJarDto>,
    pub(super) to_remove_cas_paths: Vec<String>,
}

async fn resolve_public_downloads_for_missing_cas(
    net: &NetClient,
    cf_api_key: Option<String>,
    missing_cas: &[RoomSyncFileEntry],
    skip_online_lookup: bool,
) -> HashMap<String, ResolvedPublicDownload> {
    let mut resolved = HashMap::new();
    if missing_cas.is_empty() || skip_online_lookup {
        return resolved;
    }

    let sha1_list: Vec<String> = missing_cas.iter().map(|e| e.sha1.clone()).collect();
    let mr = ModrinthClient::new(net);
    if let Ok(by_sha1) = mr.lookup_versions_by_sha1(&sha1_list).await {
        for entry in missing_cas {
            if let Some(ver) = by_sha1.get(&entry.sha1) {
                let matched_file = ver
                    .files
                    .iter()
                    .find(|f| {
                        f.sha1
                            .as_deref()
                            .is_some_and(|s| s.eq_ignore_ascii_case(&entry.sha1))
                    })
                    .or_else(|| ver.files.iter().find(|f| f.primary))
                    .or_else(|| ver.files.first());
                if let Some(file) = matched_file
                    && let Some(ref url) = file.download_url
                {
                    resolved.insert(
                        entry.relative_path.clone(),
                        ResolvedPublicDownload {
                            url: url.clone(),
                            source: "modrinth",
                            project_id: Some(ver.project_id.clone()),
                            file_id: Some(ver.version_id.clone()),
                        },
                    );
                }
            }
        }
    }

    let mut remaining_fps: Vec<u32> = Vec::new();
    let mut fp_to_entries: HashMap<u32, Vec<&RoomSyncFileEntry>> = HashMap::new();
    for entry in missing_cas {
        if resolved.contains_key(&entry.relative_path) {
            continue;
        }
        if let Some(fp) = entry.murmur2_fingerprint {
            remaining_fps.push(fp);
            fp_to_entries.entry(fp).or_default().push(entry);
        }
    }

    if !remaining_fps.is_empty() {
        let cf = CurseForgeClient::new(net, cf_api_key);
        if let Ok(matches) = cf.lookup_fingerprints(&remaining_fps).await {
            for detail in matches {
                let Some(fp) = detail.murmur2 else {
                    continue;
                };
                let Some(url) = detail.download_url else {
                    continue;
                };
                if let Some(entries) = fp_to_entries.get(&fp) {
                    for entry in entries {
                        let sha1_ok = detail
                            .sha1
                            .as_deref()
                            .is_none_or(|s| s.eq_ignore_ascii_case(&entry.sha1));
                        if sha1_ok && !resolved.contains_key(&entry.relative_path) {
                            resolved.insert(
                                entry.relative_path.clone(),
                                ResolvedPublicDownload {
                                    url: url.clone(),
                                    source: "curseforge",
                                    project_id: Some(detail.mod_id.to_string()),
                                    file_id: Some(detail.id.to_string()),
                                },
                            );
                        }
                    }
                }
            }
        }
    }

    resolved
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn plan_sync(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    cf_api_key: Option<String>,
    manifest: &RoomSyncManifest,
    target_instance: Option<&InstanceRow>,
    pin_job_id: Option<&str>,
    skip_online_lookup: bool,
) -> AppResult<SyncResolutionPlan> {
    validate_room_manifest(manifest)?;

    let mut cas_hits = Vec::new();
    let mut missing_cas = Vec::new();
    let mut p2p_config_files = Vec::new();
    let mut unchanged_configs = 0u32;

    let target_game_dir = target_instance.map(|inst| instance_game_dir(inst, paths));

    for entry in &manifest.files {
        if entry.is_cas_domain {
            let hit = {
                let _gc_guard = hold_cas_gc_read_guard().await;
                let blob_in_db = db.get_cas_blob(&entry.sha256).await?.is_some();
                let blob_on_disk = blob_path_for_sha256(&paths.store_dir, &entry.sha256).is_file();
                if blob_in_db && blob_on_disk {
                    if let Some(jid) = pin_job_id {
                        db.pin_job_blob_ref(jid, &entry.sha256).await?;
                    }
                    true
                } else {
                    false
                }
            };
            if hit {
                cas_hits.push(entry.clone());
            } else {
                missing_cas.push(entry.clone());
            }
        } else {
            let mut same_on_disk = false;
            if let Some(ref gdir) = target_game_dir {
                let candidate = gdir.join(&entry.relative_path);
                if candidate.is_file()
                    && let Ok(meta) = fs::symlink_metadata(&candidate)
                    && !meta.file_type().is_symlink()
                    && meta.len() == entry.file_size
                    && let Ok(hashes) = compute_file_hashes_streaming(&candidate)
                    && hashes.sha256.eq_ignore_ascii_case(&entry.sha256)
                {
                    same_on_disk = true;
                }
            }
            if same_on_disk {
                unchanged_configs += 1;
            } else {
                p2p_config_files.push(entry.clone());
            }
        }
    }

    let public_map =
        resolve_public_downloads_for_missing_cas(net, cf_api_key, &missing_cas, skip_online_lookup)
            .await;

    let mut public_downloads = Vec::new();
    let mut p2p_cas_files = Vec::new();
    let mut unverified_custom_jars = Vec::new();

    for entry in missing_cas {
        if let Some(dl) = public_map.get(&entry.relative_path) {
            public_downloads.push((entry, dl.clone()));
        } else {
            let lower = entry.relative_path.to_ascii_lowercase();
            if lower.starts_with("mods/")
                && (lower.ends_with(".jar") || lower.ends_with(".litemod"))
            {
                let file_name = Path::new(&entry.relative_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&entry.relative_path)
                    .to_string();
                unverified_custom_jars.push(UnverifiedCustomJarDto {
                    relative_path: entry.relative_path.clone(),
                    file_name,
                    file_size: SafeJsUint::new_saturating(entry.file_size),
                    sha256: entry.sha256.clone(),
                });
            }
            p2p_cas_files.push(entry);
        }
    }

    let mut to_remove_cas_paths = Vec::new();
    if let Some(inst) = target_instance {
        let desired: HashSet<String> = manifest
            .files
            .iter()
            .filter(|f| f.is_cas_domain)
            .map(|f| f.relative_path.to_ascii_lowercase())
            .collect();
        let existing = db.list_instance_files(&inst.id).await?;
        for row in existing {
            let rel_norm = row.relative_path.replace('\\', "/");
            if !desired.contains(&rel_norm.to_ascii_lowercase()) {
                to_remove_cas_paths.push(rel_norm);
            }
        }
    }

    Ok(SyncResolutionPlan {
        cas_hits,
        public_downloads,
        p2p_cas_files,
        p2p_config_files,
        unchanged_configs,
        unverified_custom_jars,
        to_remove_cas_paths,
    })
}

/// Computes a zero-mutation differential preview for the Guest UI before syncing.
pub async fn preview_p2p_environment_sync(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    cf_api_key: Option<String>,
    manifest: &RoomSyncManifest,
    target_instance_id: Option<&str>,
    skip_online_lookup: bool,
) -> AppResult<P2pSyncPreviewDto> {
    validate_room_manifest(manifest)?;

    let matched_rows = db
        .find_instances_by_peer_sync_fingerprint(&manifest.fingerprint_sha256)
        .await?;
    let matched_local = matched_rows.first().cloned();

    let target_instance = match target_instance_id {
        Some(id) => db.get_instance(id).await?,
        None => matched_local.clone(),
    };

    let plan = plan_sync(
        db,
        paths,
        net,
        cf_api_key,
        manifest,
        target_instance.as_ref(),
        None,
        skip_online_lookup,
    )
    .await?;

    let cas_reusable_bytes: u64 = plan.cas_hits.iter().map(|e| e.file_size).sum();
    let public_mirror_bytes: u64 = plan.public_downloads.iter().map(|(e, _)| e.file_size).sum();
    let p2p_config_bytes: u64 = plan
        .p2p_config_files
        .iter()
        .chain(plan.p2p_cas_files.iter())
        .map(|e| e.file_size)
        .sum();

    let already_synced = matched_local.is_some()
        && target_instance
            .as_ref()
            .is_some_and(|t| matched_local.as_ref().is_some_and(|m| m.id == t.id))
        && plan.public_downloads.is_empty()
        && plan.p2p_cas_files.is_empty()
        && plan.p2p_config_files.is_empty()
        && plan.to_remove_cas_paths.is_empty();

    Ok(P2pSyncPreviewDto {
        host_instance_name: manifest.instance_name.clone(),
        mc_version: manifest.mc_version.clone(),
        primary_loader: manifest.primary_loader.clone(),
        primary_loader_version: manifest.primary_loader_version.clone(),
        fingerprint_sha256: manifest.fingerprint_sha256.clone(),
        matched_local_instance_id: matched_local.as_ref().map(|i| i.id.clone()),
        matched_local_instance_name: matched_local.as_ref().map(|i| i.name.clone()),
        already_synced,
        total_files: manifest.files.len() as u32,
        cas_reusable_files: plan.cas_hits.len() as u32,
        cas_reusable_bytes: SafeJsUint::new_saturating(cas_reusable_bytes),
        public_mirror_files: plan.public_downloads.len() as u32,
        public_mirror_bytes: SafeJsUint::new_saturating(public_mirror_bytes),
        p2p_config_files: (plan.p2p_config_files.len() + plan.p2p_cas_files.len()) as u32,
        p2p_config_bytes: SafeJsUint::new_saturating(p2p_config_bytes),
        unchanged_config_files: plan.unchanged_configs,
        to_remove_files: plan.to_remove_cas_paths.len() as u32,
        unverified_custom_jars: plan.unverified_custom_jars,
    })
}
