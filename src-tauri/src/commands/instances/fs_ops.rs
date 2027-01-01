use std::fs;
use std::path::{Component, Path};
use std::sync::Arc;

use core_db::Database;
use core_launcher::{GameProcessManager, cleanup_registered_shortcuts, resolve_game_dir};
use core_modplatform::BlockedDownloadRegistry;
use core_storage::{
    disk_path_for_instance_file, invalidate_synced_dir_fingerprint,
    remove_dir_all_preserving_cas_readonly, unlink_cas_entry, unseal_file_writable,
};
use core_types::{AppError, AppResult, InstanceLockManager, ResolvedAppPaths, unix_timestamp_ms};
use uuid::Uuid;

use crate::state::AppState;

const ALLOWED_INSTANCE_SUBFOLDERS: &[&str] = &[
    "mods",
    "saves",
    "resourcepacks",
    "shaderpacks",
    "logs",
    "config",
    "crash-reports",
];

fn is_valid_single_segment_id(id: &str) -> bool {
    if id.is_empty()
        || id.len() > 128
        || id.contains('/')
        || id.contains('\\')
        || id.chars().any(char::is_control)
        || id == "."
        || id == ".."
    {
        return false;
    }
    let mut comps = Path::new(id).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

fn copy_dir_no_symlinks_verified(src: &Path, dst: &Path) -> AppResult<u64> {
    fs::create_dir_all(dst)
        .map_err(|e| AppError::io(format!("创建存档抢救目录 {}", dst.display()), e))?;
    let mut copied_files = 0u64;
    for entry in fs::read_dir(src)
        .map_err(|e| AppError::io(format!("读取待抢救存档目录 {}", src.display()), e))?
    {
        let entry = entry.map_err(|e| AppError::io("读取存档目录条目", e))?;
        let sp = entry.path();
        let meta = fs::symlink_metadata(&sp)
            .map_err(|e| AppError::io(format!("检查存档条目属性 {}", sp.display()), e))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let dp = dst.join(entry.file_name());
        if meta.is_dir() {
            copied_files += copy_dir_no_symlinks_verified(&sp, &dp)?;
        } else if meta.is_file() {
            fs::copy(&sp, &dp)
                .map_err(|e| AppError::io(format!("抢救复制存档文件 {}", sp.display()), e))?;
            let _ = unseal_file_writable(&dp);
            copied_files += 1;
        }
    }
    Ok(copied_files)
}

fn rescue_saves_or_abort(saves_dir: &Path, rescue_dst: &Path) -> AppResult<()> {
    let parent = rescue_dst.parent().ok_or_else(|| AppError::InvalidPath {
        path: rescue_dst.display().to_string(),
        reason: "存档抢救目标缺少父目录".to_string(),
    })?;
    fs::create_dir_all(parent)
        .map_err(|e| AppError::io(format!("创建存档备份目录 {}", parent.display()), e))?;

    if fs::rename(saves_dir, rescue_dst).is_ok() {
        return Ok(());
    }

    let _copied = copy_dir_no_symlinks_verified(saves_dir, rescue_dst)?;
    remove_dir_all_preserving_cas_readonly(saves_dir)?;
    Ok(())
}

/// Safe instance deletion with 4 iron guarantees:
/// 1. Validates `instance_id` as a strict single normal path segment (blocks path traversal);
/// 2. Acquires exclusive `instance_locks` write lock and confirms `!processes.is_running`;
/// 3. Rescues non-empty internal `saves/` into unique `rescued_saves/<id>_<ts>/saves`, ABORTING
///    immediately if rescue fails (zero save loss!); never deletes external `custom_game_dir`;
/// 4. Cleans `instances/<id>/` via `remove_dir_all_preserving_cas_readonly` (preserving global CAS
///    `store/blobs/` & peer instance hardlinks strictly read-only) BEFORE deleting DB row.
pub(crate) async fn delete_instance_inner(
    db: &Database,
    paths: &ResolvedAppPaths,
    processes: &GameProcessManager,
    locks: &InstanceLockManager,
    blocked_downloads: &BlockedDownloadRegistry,
    instance_id: &str,
) -> AppResult<()> {
    if !is_valid_single_segment_id(instance_id) {
        return Err(AppError::InvalidPath {
            path: instance_id.to_string(),
            reason: "安全拦截：非法实例 ID（禁止包含路径分隔符或相对穿越段）".to_string(),
        });
    }

    let owner = Uuid::now_v7();
    let id_owned = instance_id.to_string();

    locks
        .scope_owner(owner, async {
            let _lock_guard = locks.try_acquire(&id_owned, "删除实例与抢救存档")?;

            if processes.is_running(&id_owned) {
                return Err(AppError::InstanceBusy {
                    instance_id: id_owned.clone(),
                    reason: "游戏正在运行中，请先停止游戏再删除实例".to_string(),
                });
            }

            blocked_downloads.cancel_sessions_for_instance(&id_owned);

            let inst = db
                .get_instance(&id_owned)
                .await?
                .ok_or_else(|| AppError::Validation(format!("找不到实例 {id_owned}")))?;

            let inst_dir = paths.instances_dir.join(&id_owned);
            let game_dir = resolve_game_dir(paths, &inst);

            let canon_inst = dunce::canonicalize(&inst_dir).unwrap_or_else(|_| inst_dir.clone());
            let canon_game = dunce::canonicalize(&game_dir).unwrap_or_else(|_| game_dir.clone());
            let game_dir_is_internal = canon_game.starts_with(&canon_inst);

            if !game_dir_is_internal {
                let tracked_files = db.list_instance_files(&id_owned).await?;
                let gd_clone = game_dir.clone();
                let inst_dir_clone = inst_dir.clone();
                tokio::task::spawn_blocking(move || -> AppResult<()> {
                    for f in tracked_files {
                        let p_on = disk_path_for_instance_file(&gd_clone, &f.relative_path, true);
                        let p_off = disk_path_for_instance_file(&gd_clone, &f.relative_path, false);
                        if p_on.exists() {
                            let _ = unlink_cas_entry(&p_on, None);
                        }
                        if p_off.exists() {
                            let _ = unlink_cas_entry(&p_off, None);
                        }
                    }
                    if inst_dir_clone.exists() {
                        remove_dir_all_preserving_cas_readonly(&inst_dir_clone)?;
                    }
                    Ok(())
                })
                .await
                .map_err(|e| AppError::Internal(format!("清理实例目录线程异常: {e}")))??;
            } else if inst_dir.exists() {
                let saves_dir = game_dir.join("saves");
                let rescue_dst = paths
                    .canonical_data_dir
                    .join("rescued_saves")
                    .join(format!("{id_owned}_{}", unix_timestamp_ms()))
                    .join("saves");
                let inst_dir_clone = inst_dir.clone();

                tokio::task::spawn_blocking(move || -> AppResult<()> {
                    let has_non_empty_saves = fs::symlink_metadata(&saves_dir)
                        .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
                        && fs::read_dir(&saves_dir)
                            .map(|mut it| it.next().is_some())
                            .unwrap_or(false);

                    if has_non_empty_saves {
                        rescue_saves_or_abort(&saves_dir, &rescue_dst)?;
                    }

                    remove_dir_all_preserving_cas_readonly(&inst_dir_clone)?;
                    Ok(())
                })
                .await
                .map_err(|e| AppError::Internal(format!("删除实例文件线程异常: {e}")))??;
            }

            cleanup_registered_shortcuts(inst.registered_shortcuts_json.as_deref());
            db.delete_instance(&id_owned).await?;
            invalidate_synced_dir_fingerprint(&id_owned);
            processes.purge_deleted_instance_state(&id_owned);
            Ok(())
        })
        .await
}

pub(crate) fn open_directory_in_shell(target: &Path) -> AppResult<String> {
    fs::create_dir_all(target)
        .map_err(|e| AppError::io(format!("创建目录 {}", target.display()), e))?;

    let clean_target = dunce::simplified(target).to_path_buf();
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let file: Vec<u16> = clean_target
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let code = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        } as isize;
        if code <= 32 {
            return Err(AppError::Internal(format!(
                "调用系统文件资源管理器打开目录失败 (ShellExecuteW code {code})"
            )));
        }
    }
    #[cfg(target_os = "macos")]
    {
        let mut child = std::process::Command::new("open")
            .arg(&clean_target)
            .spawn()
            .map_err(|e| AppError::io("调用 Finder 打开目录", e))?;
        let _ = std::thread::Builder::new()
            .name("reap-open-folder".to_string())
            .spawn(move || {
                let _ = child.wait();
            });
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut child = std::process::Command::new("xdg-open")
            .arg(&clean_target)
            .spawn()
            .map_err(|e| AppError::io("调用系统文件管理器打开目录", e))?;
        let _ = std::thread::Builder::new()
            .name("reap-xdg-open-folder".to_string())
            .spawn(move || {
                let _ = child.wait();
            });
    }

    Ok(clean_target.display().to_string())
}

pub(super) async fn open_instance_folder_inner(
    state: &Arc<AppState>,
    instance_id: &str,
    subfolder: Option<&str>,
) -> AppResult<String> {
    let inst = state
        .db
        .get_instance(instance_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("找不到实例 {instance_id}")))?;

    let game_dir = resolve_game_dir(&state.paths, &inst);
    let target = match subfolder.map(str::trim).filter(|s| !s.is_empty()) {
        None => game_dir,
        Some(sub) => {
            if !ALLOWED_INSTANCE_SUBFOLDERS.contains(&sub) {
                return Err(AppError::Validation(format!(
                    "安全拦截：不允许直接打开非白名单目录 “{sub}”。"
                )));
            }
            game_dir.join(sub)
        }
    };

    tokio::task::spawn_blocking(move || open_directory_in_shell(&target))
        .await
        .map_err(|e| AppError::Internal(format!("打开实例目录线程异常: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_installer::create_vanilla_instance_record;
    use core_types::{BootstrapConfig, LaunchStorageMode};

    fn test_paths(root: &Path) -> ResolvedAppPaths {
        ResolvedAppPaths {
            mode: LaunchStorageMode::Portable,
            exe_dir: root.to_path_buf(),
            bootstrap_dir: root.to_path_buf(),
            bootstrap_file: root.join("bootstrap.json"),
            data_dir: root.to_path_buf(),
            canonical_data_dir: root.to_path_buf(),
            db_file: root.join("db.sqlite"),
            backups_dir: root.join("backups"),
            store_dir: root.join("store"),
            instances_dir: root.join("instances"),
            logs_dir: root.join("logs"),
            bootstrap_config: BootstrapConfig::default(),
        }
    }

    #[tokio::test]
    async fn delete_instance_rejects_path_traversal_and_aborts_if_saves_cannot_be_rescued() {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = test_paths(&dir.path().join("launcher_data"));
        fs::create_dir_all(&paths.store_dir).unwrap();
        fs::create_dir_all(&paths.instances_dir).unwrap();
        fs::create_dir_all(&paths.backups_dir).unwrap();

        let db = Database::connect_and_migrate(&paths.db_file, &paths.backups_dir)
            .await
            .expect("db");
        let locks = InstanceLockManager::new();
        let procs = GameProcessManager::with_locks(locks.clone());
        let blocked = BlockedDownloadRegistry::new();

        for bad_id in ["../store", "..", "a/b", r"a\b", ""] {
            let err = delete_instance_inner(&db, &paths, &procs, &locks, &blocked, bad_id)
                .await
                .expect_err("path traversal must be blocked");
            assert!(
                matches!(err, AppError::InvalidPath { .. }),
                "expected InvalidPath for {bad_id:?}, got {err:?}"
            );
        }
        assert!(paths.store_dir.is_dir());

        let inst = create_vanilla_instance_record(&db, &paths, "Hardcore", "1.20.1")
            .await
            .expect("create inst");
        let world_dir = paths
            .instances_dir
            .join(&inst.id)
            .join(".minecraft")
            .join("saves")
            .join("MyWorld");
        fs::create_dir_all(&world_dir).unwrap();
        fs::write(world_dir.join("level.dat"), b"PRECIOUS_WORLD").unwrap();

        let blocker = paths.canonical_data_dir.join("rescued_saves");
        fs::write(&blocker, b"blocker-file").unwrap();

        let err = delete_instance_inner(&db, &paths, &procs, &locks, &blocked, &inst.id)
            .await
            .expect_err("failed saves rescue MUST abort deletion");
        assert!(matches!(err, AppError::Io { .. }));
        assert_eq!(
            fs::read(world_dir.join("level.dat")).unwrap(),
            b"PRECIOUS_WORLD"
        );
        assert!(db.get_instance(&inst.id).await.unwrap().is_some());

        fs::remove_file(&blocker).unwrap();
        delete_instance_inner(&db, &paths, &procs, &locks, &blocked, &inst.id)
            .await
            .expect("delete succeeds once rescue path is writable");
        assert!(!paths.instances_dir.join(&inst.id).exists());
        assert!(db.get_instance(&inst.id).await.unwrap().is_none());

        let rescued_root = paths.canonical_data_dir.join("rescued_saves");
        let rescued_entry = fs::read_dir(&rescued_root)
            .unwrap()
            .next()
            .expect("rescued entry exists")
            .unwrap()
            .path();
        assert_eq!(
            fs::read(rescued_entry.join("saves/MyWorld/level.dat")).unwrap(),
            b"PRECIOUS_WORLD"
        );
    }
}
