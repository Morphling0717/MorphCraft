use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use core_db::OverrideBaselineRow;
use core_storage::unlink_cas_entry;
use core_types::{AppError, AppResult, TaskNode, unix_timestamp_ms};
use uuid::Uuid;
use zip::ZipArchive;

use super::common::StagedRemoteOverride;
use crate::modpack::ModpackOverrideEntry;
use crate::modpack::archive_guard::{
    atomic_rename_override, extract_zip_entry_to_file_bounded, is_protected_user_save_path,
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
