use std::collections::{BTreeSet, HashMap, HashSet};

use core_db::{Database, OverrideBaselineRow};
use core_net::NetClient;
use core_storage::{ContentDomain, strip_disabled_suffix};
use core_types::{AppError, AppResult, ResolvedAppPaths};

use super::common::{domain_and_file_from_rel_path, instance_game_dir, should_include_remote_file};
use super::override_merge::compute_three_way_override_plan;
use super::source_resolver::resolve_modpack_source_to_archive;
use crate::mcmod_dict::McmodDictionary;
use crate::models::{
    InstanceModpackMeta, ModpackOverrideDiffItemDto, ModpackOverrideDiffKind, ModpackUpdatePlanDto,
    PreviewModpackUpdateReq,
};
use crate::modpack::archive_guard::{
    classify_cas_domain_for_override, compute_disk_file_sha256, is_protected_user_save_path,
    is_user_preference_override,
};
use crate::modpack::{ModpackRemoteSource, parse_modpack_archive};
use crate::resolver::filename_skeleton;

/// Zero-side-effect 3-way diff preview for upgrading an existing instance to a new modpack version.
/// Accurately accounts for `version_locked` files, CurseForge `(project_id, file_id)` provenance,
/// explicit empty optional selections, and non-CAS remote config files.
pub async fn preview_modpack_update(
    db: &Database,
    paths: &ResolvedAppPaths,
    net: &NetClient,
    curseforge_api_key: Option<String>,
    req: &PreviewModpackUpdateReq,
) -> AppResult<ModpackUpdatePlanDto> {
    let inst = db
        .get_instance(&req.instance_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未找到待升级实例 ({})", req.instance_id)))?;
    let game_dir = instance_game_dir(&inst, paths);

    let handle =
        resolve_modpack_source_to_archive(paths, net, curseforge_api_key, &req.source, None)
            .await?;
    let archive_for_parse = handle.path.clone();
    let spec = tokio::task::spawn_blocking(move || parse_modpack_archive(&archive_for_parse))
        .await
        .map_err(|e| AppError::Internal(format!("解析整合包线程异常: {e}")))??;

    let current_meta: Option<InstanceModpackMeta> = inst
        .modpack_meta_json
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok());

    let existing_files = db.list_instance_files_with_blobs(&inst.id, None).await?;
    let dict = McmodDictionary::global();
    let mut user_files_preserved = 0u32;
    let mut locked_files_preserved = 0u32;
    let mut locked_paths_lower: HashSet<String> = HashSet::new();
    let mut locked_skeletons: HashSet<(ContentDomain, String)> = HashSet::new();
    let mut locked_mod_ids: HashSet<String> = HashSet::new();
    let mut locked_cf_projects: HashSet<u64> = HashSet::new();

    let mut old_modpack_unlocked_paths: HashSet<String> = HashSet::new();
    let mut old_unlocked_cf_files: HashMap<u64, HashSet<u64>> = HashMap::new();
    let mut old_unlocked_cf_paths: HashMap<u64, Vec<String>> = HashMap::new();
    let mut old_unlocked_by_skel: HashMap<(ContentDomain, String), Vec<String>> = HashMap::new();
    let mut old_unlocked_by_mod_id: HashMap<String, Vec<String>> = HashMap::new();
    let mut old_modpack_disabled_skeletons: HashSet<(ContentDomain, String)> = HashSet::new();
    let mut old_modpack_disabled_mod_ids: HashSet<String> = HashSet::new();
    let mut old_disabled_cf_projects: HashSet<u64> = HashSet::new();

    for row in &existing_files {
        if row.file.origin != "modpack" {
            user_files_preserved += 1;
            continue;
        }
        let (domain, fname) = domain_and_file_from_rel_path(&row.file.relative_path);
        let skel = filename_skeleton(&fname);
        let mid_lower = row.blob.mod_id.as_deref().map(str::to_ascii_lowercase);
        let cf_pair = if row
            .blob
            .upstream_source
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("curseforge"))
        {
            row.blob
                .upstream_project_id
                .as_deref()
                .and_then(|s| s.parse::<u64>().ok())
                .map(|pid| {
                    let fid = row
                        .blob
                        .upstream_file_id
                        .as_deref()
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0);
                    (pid, fid)
                })
        } else {
            None
        };

        if row.file.version_locked {
            locked_files_preserved += 1;
            locked_paths_lower.insert(row.file.relative_path.to_ascii_lowercase());
            if skel.len() >= 4 {
                locked_skeletons.insert((domain, skel));
            }
            if let Some(mid) = mid_lower {
                locked_mod_ids.insert(mid);
            }
            if let Some((pid, _)) = cf_pair {
                locked_cf_projects.insert(pid);
            }
            continue;
        }

        let rel_lower = row.file.relative_path.to_ascii_lowercase();
        old_modpack_unlocked_paths.insert(rel_lower.clone());
        if skel.len() >= 4 {
            old_unlocked_by_skel
                .entry((domain, skel.clone()))
                .or_default()
                .push(rel_lower.clone());
        }
        if let Some(ref mid) = mid_lower {
            old_unlocked_by_mod_id
                .entry(mid.clone())
                .or_default()
                .push(rel_lower.clone());
        }
        if let Some((pid, fid)) = cf_pair {
            old_unlocked_cf_files.entry(pid).or_default().insert(fid);
            old_unlocked_cf_paths
                .entry(pid)
                .or_default()
                .push(rel_lower.clone());
        }
        if !row.file.enabled {
            if skel.len() >= 4 {
                old_modpack_disabled_skeletons.insert((domain, skel));
            }
            if let Some(mid) = mid_lower {
                old_modpack_disabled_mod_ids.insert(mid);
            }
            if let Some((pid, _)) = cf_pair {
                old_disabled_cf_projects.insert(pid);
            }
        }
    }

    let selected_opts: Option<HashSet<String>> = req
        .selected_optional_paths
        .as_ref()
        .map(|v| v.iter().cloned().collect());

    let mut incoming_modpack_paths: HashSet<String> = HashSet::new();
    let mut incoming_remote_non_cas_paths: BTreeSet<String> = BTreeSet::new();
    let mut mods_to_add = 0u32;
    let mut mods_to_update = 0u32;
    let mut matched_old_paths: HashSet<String> = HashSet::new();
    let mut disabled_states_preserved = 0u32;

    for rf in &spec.remote_files {
        if !should_include_remote_file(rf, selected_opts.as_ref()) {
            continue;
        }
        match &rf.source {
            ModpackRemoteSource::CurseForgeFile {
                project_id,
                file_id,
            } => {
                if locked_cf_projects.contains(project_id) {
                    continue;
                }
                if old_disabled_cf_projects.contains(project_id) {
                    disabled_states_preserved += 1;
                }
                if let Some(old_fids) = old_unlocked_cf_files.get(project_id) {
                    if let Some(paths_for_pid) = old_unlocked_cf_paths.get(project_id) {
                        for p in paths_for_pid {
                            matched_old_paths.insert(p.clone());
                        }
                    }
                    if !old_fids.contains(file_id) {
                        mods_to_update += 1;
                    }
                } else {
                    mods_to_add += 1;
                }
            }
            ModpackRemoteSource::DirectUrls { .. } => {
                if is_protected_user_save_path(&rf.target_relative_path) {
                    continue;
                }
                if let Some(domain) = classify_cas_domain_for_override(&rf.target_relative_path) {
                    let clean = strip_disabled_suffix(&rf.target_relative_path)
                        .0
                        .to_ascii_lowercase();
                    let fname = clean.rsplit('/').next().unwrap_or(&clean);
                    let skel = filename_skeleton(fname);
                    let hits_short_locked = domain == ContentDomain::Mods
                        && skel.len() == 3
                        && (locked_mod_ids.contains(&skel)
                            || dict.find_by_mod_id(&skel).is_some_and(|e| {
                                e.mod_ids.iter().any(|m| locked_mod_ids.contains(m))
                            }));
                    if locked_paths_lower.contains(&clean)
                        || (skel.len() >= 4 && locked_skeletons.contains(&(domain, skel.clone())))
                        || hits_short_locked
                    {
                        continue;
                    }
                    if (skel.len() >= 4
                        && old_modpack_disabled_skeletons.contains(&(domain, skel.clone())))
                        || (domain == ContentDomain::Mods
                            && skel.len() == 3
                            && old_modpack_disabled_mod_ids.contains(&skel))
                    {
                        disabled_states_preserved += 1;
                    }
                    incoming_modpack_paths.insert(clean);
                } else {
                    incoming_remote_non_cas_paths.insert(rf.target_relative_path.clone());
                }
            }
        }
    }

    for ov in spec.overrides.iter().filter(|o| o.route_to_cas) {
        let clean = strip_disabled_suffix(&ov.relative_path)
            .0
            .to_ascii_lowercase();
        let (domain, fname) = domain_and_file_from_rel_path(&clean);
        let skel = filename_skeleton(&fname);
        let hits_short_locked = domain == ContentDomain::Mods
            && skel.len() == 3
            && (locked_mod_ids.contains(&skel)
                || dict
                    .find_by_mod_id(&skel)
                    .is_some_and(|e| e.mod_ids.iter().any(|m| locked_mod_ids.contains(m))));
        if locked_paths_lower.contains(&clean)
            || (skel.len() >= 4 && locked_skeletons.contains(&(domain, skel.clone())))
            || hits_short_locked
        {
            continue;
        }
        if (skel.len() >= 4 && old_modpack_disabled_skeletons.contains(&(domain, skel.clone())))
            || (domain == ContentDomain::Mods
                && skel.len() == 3
                && old_modpack_disabled_mod_ids.contains(&skel))
        {
            disabled_states_preserved += 1;
        }
        incoming_modpack_paths.insert(clean);
    }

    for p in &incoming_modpack_paths {
        let (domain, fname) = domain_and_file_from_rel_path(p);
        let skel = filename_skeleton(&fname);
        if old_modpack_unlocked_paths.contains(p) {
            matched_old_paths.insert(p.clone());
        } else if skel.len() >= 4
            && let Some(matches) = old_unlocked_by_skel.get(&(domain, skel.clone()))
        {
            mods_to_update += 1;
            for m in matches {
                matched_old_paths.insert(m.clone());
            }
        } else if domain == ContentDomain::Mods
            && skel.len() == 3
            && let Some(matches) = old_unlocked_by_mod_id.get(&skel)
        {
            mods_to_update += 1;
            for m in matches {
                matched_old_paths.insert(m.clone());
            }
        } else {
            mods_to_add += 1;
        }
    }
    let mods_to_remove =
        (old_modpack_unlocked_paths.len() as u32).saturating_sub(matched_old_paths.len() as u32);

    // Filter baselines whose paths are still incoming as remote non-CAS overrides so
    // `compute_three_way_override_plan` (which only inspects archive `overrides/` during preview)
    // does not falsely mark them as `CleanRemovedUpstream`.
    let baselines = db.list_override_baselines(&inst.id).await?;
    let remote_non_cas_lower: HashSet<String> = incoming_remote_non_cas_paths
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let baselines_for_archive: Vec<OverrideBaselineRow> = baselines
        .iter()
        .filter(|b| !remote_non_cas_lower.contains(&b.relative_path.to_ascii_lowercase()))
        .cloned()
        .collect();

    let archive_owned = handle.path.clone();
    let game_dir_owned = game_dir.clone();
    let spec_overrides = spec.overrides.clone();
    let override_plan = tokio::task::spawn_blocking(move || {
        compute_three_way_override_plan(
            &archive_owned,
            &game_dir_owned,
            &spec_overrides,
            &[],
            &baselines_for_archive,
        )
    })
    .await
    .map_err(|e| AppError::Internal(format!("分析三向覆写计划线程异常: {e}")))??;

    let mut overrides_fast_forward = 0u32;
    let mut overrides_keep_user_modified = 0u32;
    let mut overrides_added = 0u32;
    let mut overrides_removed = 0u32;
    let mut overrides_conflicts = Vec::new();

    let covered_by_archive_lower: HashSet<String> = override_plan
        .iter()
        .map(|s| s.relative_path.to_ascii_lowercase())
        .collect();
    for item in &override_plan {
        match item.action {
            ModpackOverrideDiffKind::FastForwardToNew => overrides_fast_forward += 1,
            ModpackOverrideDiffKind::KeepUserModified
            | ModpackOverrideDiffKind::DetachToUserFile => {
                overrides_keep_user_modified += 1;
            }
            ModpackOverrideDiffKind::AddNew => overrides_added += 1,
            ModpackOverrideDiffKind::CleanRemovedUpstream => overrides_removed += 1,
            ModpackOverrideDiffKind::ConflictBackupUserAndApplyNew
            | ModpackOverrideDiffKind::ConflictKeepUserAndWritePackNew => {
                overrides_conflicts.push(ModpackOverrideDiffItemDto {
                    relative_path: item.relative_path.clone(),
                    action: item.action,
                    reason: item.reason.clone(),
                });
            }
        }
    }

    let baseline_by_lower: HashMap<String, &OverrideBaselineRow> = baselines
        .iter()
        .map(|b| (b.relative_path.to_ascii_lowercase(), b))
        .collect();
    for rel in incoming_remote_non_cas_paths {
        let rel_lower = rel.to_ascii_lowercase();
        if covered_by_archive_lower.contains(&rel_lower) {
            continue;
        }
        let disk_path = game_dir.join(&rel);
        let local_sha = if disk_path.is_file() {
            compute_disk_file_sha256(&disk_path).ok().map(|(h, _)| h)
        } else {
            None
        };
        if let Some(base) = baseline_by_lower.get(&rel_lower) {
            if local_sha
                .as_deref()
                .is_some_and(|l| !l.eq_ignore_ascii_case(&base.baseline_sha256))
            {
                let action = if is_user_preference_override(&rel) {
                    ModpackOverrideDiffKind::ConflictKeepUserAndWritePackNew
                } else {
                    ModpackOverrideDiffKind::ConflictBackupUserAndApplyNew
                };
                overrides_conflicts.push(ModpackOverrideDiffItemDto {
                    relative_path: rel,
                    action,
                    reason: "您曾修改过此远端配置文件，更新时将自动保留备份并合并".to_string(),
                });
            } else {
                overrides_fast_forward += 1;
            }
        } else if local_sha.is_some() {
            let action = if is_user_preference_override(&rel) {
                ModpackOverrideDiffKind::ConflictKeepUserAndWritePackNew
            } else {
                ModpackOverrideDiffKind::ConflictBackupUserAndApplyNew
            };
            overrides_conflicts.push(ModpackOverrideDiffItemDto {
                relative_path: rel,
                action,
                reason: "本地已存在同名远端配置文件，更新时将自动备份后处理".to_string(),
            });
        } else {
            overrides_added += 1;
        }
    }

    let mut warnings = spec.warnings.clone();
    if inst.mc_version != spec.mc_version {
        warnings.push(format!(
            "此次更新会将 Minecraft 从 {} 变更为 {}，手动安装的旧 Mod 可能需要更新。",
            inst.mc_version, spec.mc_version
        ));
    }

    let (target_loader, target_loader_version) = spec.effective_primary_loader();
    Ok(ModpackUpdatePlanDto {
        instance_id: inst.id,
        current_pack_name: current_meta
            .as_ref()
            .map(|m| m.pack_name.clone())
            .unwrap_or_else(|| inst.name.clone()),
        current_pack_version: current_meta
            .as_ref()
            .map(|m| m.pack_version.clone())
            .unwrap_or_else(|| "未知版本".to_string()),
        target_pack_name: spec.name,
        target_pack_version: spec.version,
        current_mc_version: inst.mc_version,
        target_mc_version: spec.mc_version,
        current_loader: inst.primary_loader,
        target_loader: target_loader.to_string(),
        target_loader_version,
        mods_to_add,
        mods_to_update,
        mods_to_remove,
        user_files_preserved,
        locked_files_preserved,
        disabled_states_preserved,
        overrides_fast_forward,
        overrides_keep_user_modified,
        overrides_conflicts,
        overrides_added,
        overrides_removed,
        saves_protected: true,
        warnings,
    })
}
