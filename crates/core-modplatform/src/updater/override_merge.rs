use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use core_db::OverrideBaselineRow;
use core_storage::{
    paths_refer_to_same_physical_file, rename_preserving_case_only_change, unlink_cas_entry,
};
use core_types::{AppError, AppResult, TaskNode, unix_timestamp_ms};
use uuid::Uuid;
use zip::ZipArchive;

use super::common::{StagedRemoteOverride, allocate_non_clobbering_user_backup_rel};
use crate::models::ModpackOverrideDiffKind;
use crate::modpack::ModpackOverrideEntry;
use crate::modpack::archive_guard::{
    MAX_TOTAL_ARCHIVE_EXTRACT_BYTES, atomic_rename_override, classify_cas_domain_for_override,
    compute_disk_file_sha256, extract_zip_entry_to_file_bounded, hash_zip_entry_sha256,
    is_protected_user_save_path, is_user_preference_override,
    verify_no_symlink_or_reparse_in_ancestors,
};

pub(super) fn copy_staged_override_to_game_dir(
    staged_src: &Path,
    game_dir: &Path,
    dst: &Path,
) -> AppResult<()> {
    verify_no_symlink_or_reparse_in_ancestors(game_dir, dst)?;
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| AppError::io(format!("创建覆写父目录 {}", parent.display()), e))?;
        verify_no_symlink_or_reparse_in_ancestors(game_dir, parent)?;
    }
    let tmp_dst = dst.with_file_name(format!(
        ".{}.{}.rov.tmp",
        dst.file_name().and_then(|n| n.to_str()).unwrap_or("ovr"),
        Uuid::now_v7().simple()
    ));
    struct TmpCleanup(Option<PathBuf>);
    impl Drop for TmpCleanup {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_file(p);
            }
        }
    }
    let mut guard = TmpCleanup(Some(tmp_dst.clone()));

    fs::copy(staged_src, &tmp_dst)
        .map_err(|e| AppError::io(format!("复制远端覆写文件 {}", tmp_dst.display()), e))?;
    if fs::symlink_metadata(dst).is_ok() {
        unlink_cas_entry(dst, None)?;
    }
    atomic_rename_override(&tmp_dst, dst)?;
    guard.0 = None;
    Ok(())
}

pub(super) fn extract_fresh_overrides_and_record_baselines(
    archive_path: &Path,
    game_dir: &Path,
    instance_id: &str,
    pack_version: &str,
    overrides: &[ModpackOverrideEntry],
    remote_non_cas: &[StagedRemoteOverride],
    task_node: Option<&TaskNode>,
) -> AppResult<(u32, Vec<OverrideBaselineRow>)> {
    let f = File::open(archive_path).map_err(|e| AppError::io("打开整合包归档提取覆写文件", e))?;
    let mut zip = ZipArchive::new(f)
        .map_err(|e| AppError::Validation(format!("读取整合包 ZIP 失败: {e}")))?;

    let now = unix_timestamp_ms() as i64;
    let total_expected = remote_non_cas.len() + overrides.len();
    if let Some(node) = task_node
        && total_expected > 0
    {
        node.set_message(format!("正在解压配置文件 (0/{total_expected})..."));
    }
    let mut total_bytes = 0u64;
    let mut extracted = 0u32;
    let mut baseline_map: BTreeMap<String, OverrideBaselineRow> = BTreeMap::new();

    for rov in remote_non_cas {
        if let Some(node) = task_node
            && node.cancel_token().is_cancelled()
        {
            return Err(AppError::Canceled);
        }
        let dst = game_dir.join(&rov.relative_path);
        copy_staged_override_to_game_dir(&rov.staged_path, game_dir, &dst)?;
        extracted += 1;
        if let Some(node) = task_node
            && (extracted.is_multiple_of(64) || extracted as usize == total_expected)
        {
            node.set_message(format!(
                "正在解压配置文件 ({extracted}/{total_expected})..."
            ));
        }
        if !is_protected_user_save_path(&rov.relative_path) {
            baseline_map.insert(
                rov.relative_path.to_ascii_lowercase(),
                OverrideBaselineRow {
                    instance_id: instance_id.to_string(),
                    relative_path: rov.relative_path.clone(),
                    pack_version_id: pack_version.to_string(),
                    baseline_sha256: rov.sha256.clone(),
                    file_size: rov.size as i64,
                    updated_at: now,
                },
            );
        }
    }

    for ov in overrides {
        if let Some(node) = task_node
            && node.cancel_token().is_cancelled()
        {
            return Err(AppError::Canceled);
        }
        let mut entry = zip.by_index(ov.zip_index).map_err(|e| {
            AppError::Validation(format!(
                "读取覆写条目 {} (#{}) 失败: {e}",
                ov.zip_entry_name, ov.zip_index
            ))
        })?;
        let dst = game_dir.join(&ov.relative_path);
        let (sha256, sz) =
            extract_zip_entry_to_file_bounded(&mut entry, game_dir, &dst, &mut total_bytes)?;
        extracted += 1;
        if let Some(node) = task_node
            && (extracted.is_multiple_of(64) || extracted as usize == total_expected)
        {
            node.set_message(format!(
                "正在解压配置文件 ({extracted}/{total_expected})..."
            ));
        }

        if !is_protected_user_save_path(&ov.relative_path) {
            baseline_map.insert(
                ov.relative_path.to_ascii_lowercase(),
                OverrideBaselineRow {
                    instance_id: instance_id.to_string(),
                    relative_path: ov.relative_path.clone(),
                    pack_version_id: pack_version.to_string(),
                    baseline_sha256: sha256,
                    file_size: sz as i64,
                    updated_at: now,
                },
            );
        }
    }

    Ok((extracted, baseline_map.into_values().collect()))
}

#[derive(Debug, Clone)]
pub(super) enum IncomingOverrideSource {
    ZipEntry {
        zip_index: usize,
        entry_name: String,
    },
    StagedFile(PathBuf),
}

#[derive(Debug, Clone)]
pub(super) struct PlannedOverrideStep {
    pub(super) relative_path: String,
    pub(super) old_relative_path: Option<String>,
    pub(super) source: Option<IncomingOverrideSource>,
    pub(super) new_sha256: Option<String>,
    pub(super) new_size: u64,
    pub(super) action: ModpackOverrideDiffKind,
    pub(super) reason: String,
}

pub(super) fn compute_three_way_override_plan(
    archive_path: &Path,
    game_dir: &Path,
    spec_overrides: &[ModpackOverrideEntry],
    remote_non_cas: &[StagedRemoteOverride],
    baselines: &[OverrideBaselineRow],
) -> AppResult<Vec<PlannedOverrideStep>> {
    let f =
        File::open(archive_path).map_err(|e| AppError::io("打开新版整合包分析三向覆写差异", e))?;
    let mut zip = ZipArchive::new(f)
        .map_err(|e| AppError::Validation(format!("读取新版整合包 ZIP 失败: {e}")))?;

    let mut base_map: BTreeMap<String, &OverrideBaselineRow> = BTreeMap::new();
    for b in baselines {
        if !is_protected_user_save_path(&b.relative_path)
            && classify_cas_domain_for_override(&b.relative_path).is_none()
        {
            base_map.insert(b.relative_path.to_ascii_lowercase(), b);
        }
    }

    let mut total_planned_bytes = 0u64;
    let mut new_map: BTreeMap<String, (String, IncomingOverrideSource, String, u64)> =
        BTreeMap::new();
    for rov in remote_non_cas {
        if is_protected_user_save_path(&rov.relative_path) {
            continue;
        }
        total_planned_bytes = total_planned_bytes.saturating_add(rov.size);
        if total_planned_bytes > MAX_TOTAL_ARCHIVE_EXTRACT_BYTES {
            return Err(AppError::Validation(
                "整合包整包覆写累计体积超出 8 GiB 安全上限，已中止".to_string(),
            ));
        }
        new_map.insert(
            rov.relative_path.to_ascii_lowercase(),
            (
                rov.relative_path.clone(),
                IncomingOverrideSource::StagedFile(rov.staged_path.clone()),
                rov.sha256.clone(),
                rov.size,
            ),
        );
    }
    for ov in spec_overrides.iter().filter(|o| !o.route_to_cas) {
        if is_protected_user_save_path(&ov.relative_path) {
            continue;
        }
        let mut entry = zip.by_index(ov.zip_index).map_err(|e| {
            AppError::Validation(format!(
                "读取覆写条目 {} (#{}) 失败: {e}",
                ov.zip_entry_name, ov.zip_index
            ))
        })?;
        let (new_sha, new_sz) = hash_zip_entry_sha256(&mut entry)?;
        total_planned_bytes = total_planned_bytes.saturating_add(new_sz);
        if total_planned_bytes > MAX_TOTAL_ARCHIVE_EXTRACT_BYTES {
            return Err(AppError::Validation(
                "整合包整包覆写累计体积超出 8 GiB 安全上限，已中止".to_string(),
            ));
        }
        new_map.insert(
            ov.relative_path.to_ascii_lowercase(),
            (
                ov.relative_path.clone(),
                IncomingOverrideSource::ZipEntry {
                    zip_index: ov.zip_index,
                    entry_name: ov.zip_entry_name.clone(),
                },
                new_sha,
                new_sz,
            ),
        );
    }

    let mut union_keys: BTreeSet<String> = BTreeSet::new();
    union_keys.extend(base_map.keys().cloned());
    union_keys.extend(new_map.keys().cloned());

    let mut plan = Vec::new();
    for key_lower in union_keys {
        let base = base_map.get(&key_lower).copied();
        let incoming = new_map.get(&key_lower);
        let rel = incoming
            .map(|(new_rel, _, _, _)| new_rel.clone())
            .or_else(|| base.map(|b| b.relative_path.clone()))
            .unwrap_or(key_lower);
        let old_relative_path = base
            .map(|b| b.relative_path.clone())
            .filter(|old_rel| old_rel != &rel);

        let probe_path = old_relative_path
            .as_deref()
            .map(|old_rel| game_dir.join(old_rel))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| game_dir.join(&rel));
        let local_sha = if probe_path.is_file() {
            compute_disk_file_sha256(&probe_path).ok().map(|(h, _)| h)
        } else {
            None
        };

        match (base, local_sha.as_deref(), incoming) {
            (Some(b), Some(l), None) => {
                if l.eq_ignore_ascii_case(&b.baseline_sha256) {
                    plan.push(PlannedOverrideStep {
                        relative_path: rel,
                        old_relative_path: None,
                        source: None,
                        new_sha256: None,
                        new_size: 0,
                        action: ModpackOverrideDiffKind::CleanRemovedUpstream,
                        reason: "新版整合包已移除该未改动配置文件，将自动清理".to_string(),
                    });
                } else {
                    plan.push(PlannedOverrideStep {
                        relative_path: rel,
                        old_relative_path: None,
                        source: None,
                        new_sha256: None,
                        new_size: 0,
                        action: ModpackOverrideDiffKind::DetachToUserFile,
                        reason: "新版整合包已移除该文件，但您曾修改过，已转为您的个人保留文件"
                            .to_string(),
                    });
                }
            }
            (Some(_), None, None) | (None, _, None) => {}
            (None, None, Some((_, src, n_sha, n_sz))) => {
                plan.push(PlannedOverrideStep {
                    relative_path: rel,
                    old_relative_path: None,
                    source: Some(src.clone()),
                    new_sha256: Some(n_sha.clone()),
                    new_size: *n_sz,
                    action: ModpackOverrideDiffKind::AddNew,
                    reason: "新版整合包新增配置/资源文件".to_string(),
                });
            }
            (None, Some(l), Some((_, src, n_sha, n_sz))) => {
                if l.eq_ignore_ascii_case(n_sha) {
                    plan.push(PlannedOverrideStep {
                        relative_path: rel,
                        old_relative_path: None,
                        source: Some(src.clone()),
                        new_sha256: Some(n_sha.clone()),
                        new_size: *n_sz,
                        action: ModpackOverrideDiffKind::KeepUserModified,
                        reason: "本地内容已与新版完全一致".to_string(),
                    });
                } else if is_user_preference_override(&rel) {
                    plan.push(PlannedOverrideStep {
                        relative_path: rel,
                        old_relative_path: None,
                        source: Some(src.clone()),
                        new_sha256: Some(n_sha.clone()),
                        new_size: *n_sz,
                        action: ModpackOverrideDiffKind::ConflictKeepUserAndWritePackNew,
                        reason:
                            "个人偏好文件与新版存在差异：优先保留您的设置，新版另存为 .pack-new"
                                .to_string(),
                    });
                } else {
                    plan.push(PlannedOverrideStep {
                        relative_path: rel,
                        old_relative_path: None,
                        source: Some(src.clone()),
                        new_sha256: Some(n_sha.clone()),
                        new_size: *n_sz,
                        action: ModpackOverrideDiffKind::ConflictBackupUserAndApplyNew,
                        reason: "本地存在同名自定义配置：将旧文件备份为 .user.bak 并应用新版配置"
                            .to_string(),
                    });
                }
            }
            (Some(b), Some(l), Some((_, src, n_sha, n_sz))) => {
                if l.eq_ignore_ascii_case(n_sha) {
                    plan.push(PlannedOverrideStep {
                        relative_path: rel,
                        old_relative_path,
                        source: Some(src.clone()),
                        new_sha256: Some(n_sha.clone()),
                        new_size: *n_sz,
                        action: ModpackOverrideDiffKind::KeepUserModified,
                        reason: "本地文件已与新版一致".to_string(),
                    });
                } else if l.eq_ignore_ascii_case(&b.baseline_sha256)
                    && !n_sha.eq_ignore_ascii_case(&b.baseline_sha256)
                {
                    plan.push(PlannedOverrideStep {
                        relative_path: rel,
                        old_relative_path,
                        source: Some(src.clone()),
                        new_sha256: Some(n_sha.clone()),
                        new_size: *n_sz,
                        action: ModpackOverrideDiffKind::FastForwardToNew,
                        reason: "您未改动此配置，自动快进更新至整合包新版".to_string(),
                    });
                } else if !l.eq_ignore_ascii_case(&b.baseline_sha256)
                    && n_sha.eq_ignore_ascii_case(&b.baseline_sha256)
                {
                    plan.push(PlannedOverrideStep {
                        relative_path: rel,
                        old_relative_path,
                        source: Some(src.clone()),
                        new_sha256: Some(n_sha.clone()),
                        new_size: *n_sz,
                        action: ModpackOverrideDiffKind::KeepUserModified,
                        reason: "新版整合包未改动此文件，100% 原样保留您的自定义修改".to_string(),
                    });
                } else if is_user_preference_override(&rel) {
                    plan.push(PlannedOverrideStep {
                        relative_path: rel,
                        old_relative_path,
                        source: Some(src.clone()),
                        new_sha256: Some(n_sha.clone()),
                        new_size: *n_sz,
                        action: ModpackOverrideDiffKind::ConflictKeepUserAndWritePackNew,
                        reason:
                            "您与新版整合包同时修改了个人偏好文件：保留您的文件，新版写入 .pack-new"
                                .to_string(),
                    });
                } else {
                    plan.push(PlannedOverrideStep {
                        relative_path: rel,
                        old_relative_path,
                        source: Some(src.clone()),
                        new_sha256: Some(n_sha.clone()),
                        new_size: *n_sz,
                        action: ModpackOverrideDiffKind::ConflictBackupUserAndApplyNew,
                        reason: "您与新版整合包同时修改了该配置：已将您的版本备份为 .user.bak 并应用新版防崩".to_string(),
                    });
                }
            }
            (Some(_), None, Some((_, src, n_sha, n_sz))) => {
                plan.push(PlannedOverrideStep {
                    relative_path: rel,
                    old_relative_path: None,
                    source: Some(src.clone()),
                    new_sha256: Some(n_sha.clone()),
                    new_size: *n_sz,
                    action: ModpackOverrideDiffKind::AddNew,
                    reason: "补回新版整合包配置文件".to_string(),
                });
            }
        }
    }

    Ok(plan)
}

fn write_incoming_override<R: std::io::Read + std::io::Seek>(
    zip: &mut ZipArchive<R>,
    source: &IncomingOverrideSource,
    game_dir: &Path,
    dst: &Path,
    total_extracted: &mut u64,
) -> AppResult<(String, u64)> {
    match source {
        IncomingOverrideSource::ZipEntry {
            zip_index,
            entry_name,
        } => {
            let mut entry = zip.by_index(*zip_index).map_err(|e| {
                AppError::Validation(format!(
                    "定位覆写条目 {entry_name} (#{zip_index}) 失败: {e}"
                ))
            })?;
            extract_zip_entry_to_file_bounded(&mut entry, game_dir, dst, total_extracted)
        }
        IncomingOverrideSource::StagedFile(staged_src) => {
            copy_staged_override_to_game_dir(staged_src, game_dir, dst)?;
            compute_disk_file_sha256(dst)
        }
    }
}

fn prune_empty_parent_dirs(game_dir: &Path, file_path: &Path) {
    let mut cur = file_path.parent();
    while let Some(dir) = cur {
        if dir == game_dir || !dir.starts_with(game_dir) {
            break;
        }
        if fs::remove_dir(dir).is_err() {
            break;
        }
        cur = dir.parent();
    }
}

pub(super) fn apply_three_way_override_plan(
    archive_path: &Path,
    game_dir: &Path,
    instance_id: &str,
    new_pack_version: &str,
    plan: &[PlannedOverrideStep],
) -> AppResult<(u32, u32, Vec<String>, Vec<OverrideBaselineRow>)> {
    let f =
        File::open(archive_path).map_err(|e| AppError::io("打开新版整合包执行三向覆写合并", e))?;
    let mut zip = ZipArchive::new(f)
        .map_err(|e| AppError::Validation(format!("读取新版整合包 ZIP 失败: {e}")))?;

    let now = unix_timestamp_ms() as i64;
    let mut total_extracted = 0u64;
    let mut overrides_updated = 0u32;
    let mut overrides_preserved_user = 0u32;
    let mut conflict_backups = Vec::new();
    let mut new_baselines = Vec::new();

    for step in plan {
        if step.action != ModpackOverrideDiffKind::CleanRemovedUpstream
            || is_protected_user_save_path(&step.relative_path)
        {
            continue;
        }
        let dst = game_dir.join(&step.relative_path);
        if dst.is_file() {
            verify_no_symlink_or_reparse_in_ancestors(game_dir, &dst)?;
            unlink_cas_entry(&dst, None)?;
            prune_empty_parent_dirs(game_dir, &dst);
        }
    }

    for step in plan {
        if step.action == ModpackOverrideDiffKind::CleanRemovedUpstream
            || is_protected_user_save_path(&step.relative_path)
        {
            continue;
        }
        let dst = game_dir.join(&step.relative_path);

        match step.action {
            ModpackOverrideDiffKind::AddNew | ModpackOverrideDiffKind::FastForwardToNew => {
                if let Some(src) = step.source.as_ref() {
                    let (sha256, sz) = write_incoming_override(
                        &mut zip,
                        src,
                        game_dir,
                        &dst,
                        &mut total_extracted,
                    )?;
                    if let Some(old_rel) = step.old_relative_path.as_deref()
                        && old_rel != step.relative_path
                    {
                        let old_dst = game_dir.join(old_rel);
                        if old_dst.is_file() && !paths_refer_to_same_physical_file(&old_dst, &dst) {
                            verify_no_symlink_or_reparse_in_ancestors(game_dir, &old_dst)?;
                            unlink_cas_entry(&old_dst, None)?;
                        }
                    }
                    overrides_updated += 1;
                    new_baselines.push(OverrideBaselineRow {
                        instance_id: instance_id.to_string(),
                        relative_path: step.relative_path.clone(),
                        pack_version_id: new_pack_version.to_string(),
                        baseline_sha256: sha256,
                        file_size: sz as i64,
                        updated_at: now,
                    });
                }
            }
            ModpackOverrideDiffKind::KeepUserModified => {
                if let Some(old_rel) = step.old_relative_path.as_deref()
                    && old_rel != step.relative_path
                {
                    let old_dst = game_dir.join(old_rel);
                    if old_dst.is_file() {
                        verify_no_symlink_or_reparse_in_ancestors(game_dir, &old_dst)?;
                        verify_no_symlink_or_reparse_in_ancestors(game_dir, &dst)?;
                        rename_preserving_case_only_change(&old_dst, &dst)?;
                    }
                }
                overrides_preserved_user += 1;
                if let Some(n_sha) = step.new_sha256.as_ref() {
                    new_baselines.push(OverrideBaselineRow {
                        instance_id: instance_id.to_string(),
                        relative_path: step.relative_path.clone(),
                        pack_version_id: new_pack_version.to_string(),
                        baseline_sha256: n_sha.clone(),
                        file_size: step.new_size as i64,
                        updated_at: now,
                    });
                }
            }
            ModpackOverrideDiffKind::CleanRemovedUpstream => {}
            ModpackOverrideDiffKind::DetachToUserFile => {
                overrides_preserved_user += 1;
            }
            ModpackOverrideDiffKind::ConflictKeepUserAndWritePackNew => {
                overrides_preserved_user += 1;
                if let Some(old_rel) = step.old_relative_path.as_deref()
                    && old_rel != step.relative_path
                {
                    let old_dst = game_dir.join(old_rel);
                    if old_dst.is_file() {
                        verify_no_symlink_or_reparse_in_ancestors(game_dir, &old_dst)?;
                        verify_no_symlink_or_reparse_in_ancestors(game_dir, &dst)?;
                        rename_preserving_case_only_change(&old_dst, &dst)?;
                    }
                }
                if let Some(src) = step.source.as_ref() {
                    let pack_new_rel = format!("{}.pack-new", step.relative_path);
                    let pack_new_dst = game_dir.join(&pack_new_rel);
                    let (sha256, sz) = write_incoming_override(
                        &mut zip,
                        src,
                        game_dir,
                        &pack_new_dst,
                        &mut total_extracted,
                    )?;
                    conflict_backups.push(pack_new_rel);
                    new_baselines.push(OverrideBaselineRow {
                        instance_id: instance_id.to_string(),
                        relative_path: step.relative_path.clone(),
                        pack_version_id: new_pack_version.to_string(),
                        baseline_sha256: sha256,
                        file_size: sz as i64,
                        updated_at: now,
                    });
                }
            }
            ModpackOverrideDiffKind::ConflictBackupUserAndApplyNew => {
                let existing_user_src = step
                    .old_relative_path
                    .as_deref()
                    .map(|old_rel| game_dir.join(old_rel))
                    .filter(|p| p.is_file())
                    .unwrap_or_else(|| dst.clone());
                if existing_user_src.is_file() {
                    verify_no_symlink_or_reparse_in_ancestors(game_dir, &existing_user_src)?;
                    let bak_rel =
                        allocate_non_clobbering_user_backup_rel(game_dir, &step.relative_path);
                    let bak_dst = game_dir.join(&bak_rel);
                    verify_no_symlink_or_reparse_in_ancestors(game_dir, &bak_dst)?;
                    if let Some(parent) = bak_dst.parent() {
                        fs::create_dir_all(parent).map_err(|e| {
                            AppError::io(format!("创建冲突备份目录 {}", parent.display()), e)
                        })?;
                    }
                    fs::copy(&existing_user_src, &bak_dst).map_err(|e| {
                        AppError::io(
                            format!("无法创建冲突备份 {}，已中止覆盖您的配置", bak_dst.display()),
                            e,
                        )
                    })?;
                    conflict_backups.push(bak_rel);
                }
                if let Some(src) = step.source.as_ref() {
                    let (sha256, sz) = write_incoming_override(
                        &mut zip,
                        src,
                        game_dir,
                        &dst,
                        &mut total_extracted,
                    )?;
                    if let Some(old_rel) = step.old_relative_path.as_deref()
                        && old_rel != step.relative_path
                    {
                        let old_dst = game_dir.join(old_rel);
                        if old_dst.is_file() && !paths_refer_to_same_physical_file(&old_dst, &dst) {
                            verify_no_symlink_or_reparse_in_ancestors(game_dir, &old_dst)?;
                            unlink_cas_entry(&old_dst, None)?;
                        }
                    }
                    overrides_updated += 1;
                    new_baselines.push(OverrideBaselineRow {
                        instance_id: instance_id.to_string(),
                        relative_path: step.relative_path.clone(),
                        pack_version_id: new_pack_version.to_string(),
                        baseline_sha256: sha256,
                        file_size: sz as i64,
                        updated_at: now,
                    });
                }
            }
        }
    }

    Ok((
        overrides_updated,
        overrides_preserved_user,
        conflict_backups,
        new_baselines,
    ))
}
