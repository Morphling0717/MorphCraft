use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};

use core_types::{AppError, AppResult};
use tracing::warn;
use uuid::Uuid;

use crate::linker::{
    atomic_rename_with_backoff, mark_staging_dir_hidden, remove_dir_all_preserving_cas_readonly,
};
use crate::world_peeler::is_safe_archive_rel_path;

/// Hard safety cap for mutable config dirs archived into a snapshot (128 MiB raw).
const MAX_CONFIG_ARCHIVE_RAW_BYTES: u64 = 128 * 1024 * 1024;

/// Strict allowlist of mutable config directories ever touched by snapshots.
/// `saves/`, `screenshots/`, `journeymap/`, `xaero*`, `schematics/`, `options.txt`, `servers.dat`
/// are PHYSICALLY IMPOSSIBLE to include or overwrite!
pub(super) const SNAPSHOT_CONFIG_ALLOWLIST: &[&str] = &["config", "defaultconfigs", "kubejs"];

pub(super) fn pack_config_dirs_tar_zst(
    game_dir: &Path,
    archive_dst: &Path,
) -> AppResult<(Vec<String>, u64, u32)> {
    let mut present_dirs = Vec::new();
    for &dir_name in SNAPSHOT_CONFIG_ALLOWLIST {
        let p = game_dir.join(dir_name);
        if fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
            present_dirs.push(dir_name.to_string());
        }
    }

    if present_dirs.is_empty() {
        return Ok((Vec::new(), 0, 0));
    }

    if let Some(parent) = archive_dst.parent() {
        fs::create_dir_all(parent).map_err(|e| AppError::io("创建快照目录", e))?;
    }

    let tmp_archive = archive_dst.with_extension("tar.zst.tmp");
    struct TmpArchiveGuard(Option<PathBuf>);
    impl Drop for TmpArchiveGuard {
        fn drop(&mut self) {
            if let Some(p) = self.0.take() {
                let _ = fs::remove_file(p);
            }
        }
    }
    let mut tmp_guard = TmpArchiveGuard(Some(tmp_archive.clone()));

    let out_file =
        File::create(&tmp_archive).map_err(|e| AppError::io("创建配置快照临时归档", e))?;
    let encoder = zstd::stream::write::Encoder::new(out_file, 3)
        .map_err(|e| AppError::io("初始化 Zstd 压缩器", e))?;
    let mut tar_builder = tar::Builder::new(encoder);
    tar_builder.follow_symlinks(false);

    let mut total_raw_bytes = 0u64;
    let mut skipped_files = 0u32;
    for dir_name in &present_dirs {
        let root_dir = game_dir.join(dir_name);
        append_dir_no_symlinks(
            &mut tar_builder,
            &root_dir,
            Path::new(dir_name),
            &mut total_raw_bytes,
            &mut skipped_files,
        )?;
    }

    let encoder = tar_builder
        .into_inner()
        .map_err(|e| AppError::io("结束配置 tar 流", e))?;
    let file = encoder
        .finish()
        .map_err(|e| AppError::io("结束配置 Zstd 压缩", e))?;
    let _ = file.sync_all();
    drop(file);

    atomic_rename_with_backoff(&tmp_archive, archive_dst)?;
    tmp_guard.0 = None;
    let archive_bytes = fs::metadata(archive_dst).map(|m| m.len()).unwrap_or(0);
    Ok((present_dirs, archive_bytes, skipped_files))
}

fn append_dir_no_symlinks<W: std::io::Write>(
    builder: &mut tar::Builder<W>,
    src_dir: &Path,
    rel_prefix: &Path,
    total_raw_bytes: &mut u64,
    skipped_files: &mut u32,
) -> AppResult<()> {
    let entries = match fs::read_dir(src_dir) {
        Ok(rd) => rd,
        Err(_) => return Ok(()),
    };

    for entry in entries.flatten() {
        let sp = entry.path();
        let Ok(meta) = fs::symlink_metadata(&sp) else {
            continue;
        };
        // Security iron rule: strictly skip symlinks/junctions so snapshots can never escape `game_dir`
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let lower = name_str.to_ascii_lowercase();
        if lower.ends_with(".tmp") || lower.ends_with(".lock") {
            continue;
        }

        let archive_rel = rel_prefix.join(&name);
        if meta.is_dir() {
            let _ = builder.append_dir(&archive_rel, &sp);
            append_dir_no_symlinks(builder, &sp, &archive_rel, total_raw_bytes, skipped_files)?;
        } else if meta.is_file() {
            let len = meta.len();
            if total_raw_bytes.saturating_add(len) > MAX_CONFIG_ARCHIVE_RAW_BYTES {
                warn!(
                    file = %archive_rel.display(),
                    len,
                    "Skipping oversized file in config snapshot (128 MiB cap reached)"
                );
                *skipped_files = skipped_files.saturating_add(1);
                continue;
            }
            match File::open(&sp) {
                Ok(mut f) => {
                    builder.append_file(&archive_rel, &mut f).map_err(|e| {
                        AppError::io(format!("写入配置归档 {}", archive_rel.display()), e)
                    })?;
                    *total_raw_bytes = total_raw_bytes.saturating_add(len);
                }
                Err(err) => {
                    warn!(
                        file = %archive_rel.display(),
                        error = %err,
                        "Skipping locked/unreadable config file during snapshot"
                    );
                    *skipped_files = skipped_files.saturating_add(1);
                }
            }
        }
    }
    Ok(())
}

/// Step 1 of atomic config rollback: extracts and security-validates `<snap_id>_config.tar.zst`
/// into a hidden staging directory BEFORE any live `mods/` or `config/` files are mutated.
pub(super) fn stage_config_archive_for_rollback(
    archive_path: Option<&Path>,
    game_dir: &Path,
) -> AppResult<Option<PathBuf>> {
    let Some(arch) = archive_path else {
        return Ok(None);
    };
    let staging = game_dir.join(format!(".morph_cfg_restore_{}", Uuid::now_v7().simple()));
    fs::create_dir_all(&staging).map_err(|e| AppError::io("创建配置回滚暂存目录", e))?;
    mark_staging_dir_hidden(&staging);

    let extract_res = (|| -> AppResult<()> {
        let f = File::open(arch).map_err(|e| AppError::io("打开配置快照归档", e))?;
        let decoder = zstd::stream::read::Decoder::new(BufReader::new(f))
            .map_err(|e| AppError::io("初始化 Zstd 解压器", e))?;
        let mut archive = tar::Archive::new(decoder);

        let mut extracted_bytes = 0u64;
        for entry_res in archive
            .entries()
            .map_err(|e| AppError::Validation(format!("读取配置快照 tar 失败: {e}")))?
        {
            let mut entry =
                entry_res.map_err(|e| AppError::Validation(format!("解析配置条目失败: {e}")))?;
            let entry_type = entry.header().entry_type();
            if !entry_type.is_file() && !entry_type.is_dir() {
                continue;
            }
            let rel_path = entry
                .path()
                .map_err(|e| AppError::Validation(format!("无效配置归档路径: {e}")))?;
            let rel_str = rel_path.to_string_lossy().replace('\\', "/");
            if !is_safe_archive_rel_path(&rel_str) {
                return Err(AppError::Validation(format!(
                    "安全拦截：配置快照包含非法路径 ({rel_str})"
                )));
            }
            let top = rel_str.split('/').next().unwrap_or("");
            if !SNAPSHOT_CONFIG_ALLOWLIST.contains(&top) {
                return Err(AppError::Validation(format!(
                    "安全拦截：配置快照试图越权写入受保护目录 ({rel_str})"
                )));
            }

            let dst = staging.join(&rel_str);
            if entry_type.is_dir() {
                fs::create_dir_all(&dst).map_err(|e| AppError::io("创建配置暂存子目录", e))?;
            } else {
                let sz = entry.size();
                if extracted_bytes.saturating_add(sz) > MAX_CONFIG_ARCHIVE_RAW_BYTES * 2 {
                    return Err(AppError::Validation(
                        "配置快照解压体积超出安全上限".to_string(),
                    ));
                }
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| AppError::io("创建配置暂存父目录", e))?;
                }
                let mut out =
                    File::create(&dst).map_err(|e| AppError::io("写出配置恢复文件", e))?;
                std::io::copy(&mut entry, &mut out)
                    .map_err(|e| AppError::io("解压配置恢复文件", e))?;
                extracted_bytes = extracted_bytes.saturating_add(sz);
            }
        }
        Ok(())
    })();

    if let Err(err) = extract_res {
        let _ = remove_dir_all_preserving_cas_readonly(&staging);
        return Err(err);
    }
    Ok(Some(staging))
}

/// Step 2 of atomic config rollback: swaps pre-verified staged directories into place across
/// all 3 allowlisted dirs (`config/`, `defaultconfigs/`, `kubejs/`), removing post-snapshot dirs
/// when the target snapshot had none, with full rollback on mid-swap error.
pub(super) fn commit_staged_config_dirs_atomically(
    staging_opt: Option<&Path>,
    game_dir: &Path,
    dirs_included: &[String],
) -> AppResult<bool> {
    let mut touched_any = false;
    let mut swapped_backups: Vec<(PathBuf, PathBuf, bool)> = Vec::new();

    let swap_res: AppResult<()> = (|| {
        for &dir_name in SNAPSHOT_CONFIG_ALLOWLIST {
            let live_dir = game_dir.join(dir_name);
            let live_is_real_dir = fs::symlink_metadata(&live_dir)
                .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());
            let staged_dir = staging_opt.map(|s| s.join(dir_name));
            let should_restore = staging_opt.is_some()
                && (dirs_included.iter().any(|d| d == dir_name)
                    || staged_dir.as_ref().is_some_and(|d| d.exists()));

            if !should_restore {
                if live_is_real_dir {
                    let old_dir = game_dir.join(format!(
                        ".morph_cfg_old_{}_{dir_name}",
                        Uuid::now_v7().simple()
                    ));
                    atomic_rename_with_backoff(&live_dir, &old_dir)?;
                    swapped_backups.push((live_dir, old_dir, false));
                    touched_any = true;
                }
                continue;
            }

            let staged_dir = staged_dir.expect("staging_opt is Some when should_restore is true");
            if !staged_dir.exists() {
                fs::create_dir_all(&staged_dir)
                    .map_err(|e| AppError::io("创建空配置目标目录", e))?;
            }

            let old_dir = game_dir.join(format!(
                ".morph_cfg_old_{}_{dir_name}",
                Uuid::now_v7().simple()
            ));
            if live_is_real_dir {
                atomic_rename_with_backoff(&live_dir, &old_dir)?;
            }

            if let Err(err) = atomic_rename_with_backoff(&staged_dir, &live_dir) {
                if live_is_real_dir && old_dir.exists() {
                    let _ = atomic_rename_with_backoff(&old_dir, &live_dir);
                }
                return Err(err);
            }
            if live_is_real_dir {
                swapped_backups.push((live_dir, old_dir, true));
            }
            touched_any = true;
        }
        Ok(())
    })();

    if let Err(err) = swap_res {
        for (live_dir, old_dir, installed_new) in swapped_backups.into_iter().rev() {
            if installed_new && live_dir.exists() {
                let _ = remove_dir_all_preserving_cas_readonly(&live_dir);
            }
            if old_dir.exists() {
                let _ = atomic_rename_with_backoff(&old_dir, &live_dir);
            }
        }
        if let Some(staging) = staging_opt {
            let _ = remove_dir_all_preserving_cas_readonly(staging);
        }
        return Err(err);
    }

    for (_, old_dir, _) in swapped_backups {
        if old_dir.exists() {
            let _ = remove_dir_all_preserving_cas_readonly(&old_dir);
        }
    }
    if let Some(staging) = staging_opt {
        let _ = remove_dir_all_preserving_cas_readonly(staging);
    }
    Ok(touched_any)
}
