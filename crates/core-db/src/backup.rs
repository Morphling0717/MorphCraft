use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use core_types::{AppError, AppResult, unix_timestamp_ms};
use sqlx::SqlitePool;
use tracing::{info, warn};

/// Creates a pre-migration hot snapshot outside the active DB file.
///
/// Primary strategy: SQLite `VACUUM INTO ?` (atomic, WAL-safe, compacted).
/// Fallback strategy: If light page corruption causes `VACUUM INTO` to fail, copies
/// `db.sqlite` together with `-wal` and `-shm` raw bytes (verifying sidecar copy integrity)
/// to preserve the full recovery scene.
pub async fn backup_before_migration(
    pool: &SqlitePool,
    db_file: &Path,
    backups_dir: &Path,
) -> AppResult<Option<PathBuf>> {
    if !db_file.exists() {
        return Ok(None);
    }
    let meta = fs::metadata(db_file)
        .map_err(|e| AppError::io(format!("读取数据库文件信息 {}", db_file.display()), e))?;
    if meta.len() == 0 {
        return Ok(None);
    }

    fs::create_dir_all(backups_dir)
        .map_err(|e| AppError::io(format!("创建数据库备份目录 {}", backups_dir.display()), e))?;

    let ts = unix_timestamp_ms();
    let target = backups_dir.join(format!("db_pre_migrate_{ts}.sqlite"));
    let target_str = target.to_string_lossy().to_string();

    match sqlx::query("VACUUM INTO ?")
        .bind(&target_str)
        .execute(pool)
        .await
    {
        Ok(_) => {
            info!(backup = %target.display(), "Created VACUUM INTO pre-migration backup");
            Ok(Some(target))
        }
        Err(vacuum_err) => {
            warn!(
                error = %vacuum_err,
                "VACUUM INTO failed; falling back to raw db + wal byte copy"
            );
            let _ = fs::remove_file(&target);
            fs::copy(db_file, &target)
                .map_err(|e| AppError::io(format!("原始备份数据库 {}", target.display()), e))?;
            for suffix in ["-wal", "-shm"] {
                let sidecar = PathBuf::from(format!("{}{}", db_file.display(), suffix));
                let sidecar_dst = PathBuf::from(format!("{}{}", target.display(), suffix));
                match fs::copy(&sidecar, &sidecar_dst) {
                    Ok(_) => {}
                    Err(e) if e.kind() == ErrorKind::NotFound => {}
                    Err(e) => {
                        return Err(AppError::io(
                            format!("备份数据库 WAL 附属文件 {}", sidecar.display()),
                            e,
                        ));
                    }
                }
            }
            Ok(Some(target))
        }
    }
}
