use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use core_db::{CasBlobRow, Database};
use core_storage::{
    ContentDomain, PendingMutation, apply_add_blob_with_state_now, remove_instance_file,
};
use core_types::{AppError, InstanceLockManager, ResolvedAppPaths};

use super::{BlockedCaptureCallback, BlockedFileSpec};

fn domain_and_file_from_rel_path(rel_path: &str) -> (ContentDomain, String) {
    let norm = rel_path.replace('\\', "/");
    let (dir, rest) = norm.split_once('/').unwrap_or(("mods", norm.as_str()));
    let domain = match dir.to_ascii_lowercase().as_str() {
        "resourcepacks" => ContentDomain::ResourcePacks,
        "shaderpacks" => ContentDomain::ShaderPacks,
        _ => ContentDomain::Mods,
    };
    let file_name = rest.rsplit('/').next().unwrap_or(rest).to_string();
    (domain, file_name)
}

#[allow(clippy::too_many_arguments)]
pub fn make_instance_capture_callback(
    db: Database,
    paths: ResolvedAppPaths,
    instance_locks: InstanceLockManager,
    is_running: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    instance_id: String,
    game_dir: PathBuf,
    user_mod_ids: HashSet<String>,
) -> BlockedCaptureCallback {
    Arc::new(move |spec: BlockedFileSpec, blob: CasBlobRow| {
        let db = db.clone();
        let paths = paths.clone();
        let instance_locks = instance_locks.clone();
        let is_running = is_running.clone();
        let instance_id = instance_id.clone();
        let game_dir = game_dir.clone();
        let user_mod_ids = user_mod_ids.clone();
        Box::pin(async move {
            if db.get_instance(&instance_id).await?.is_none() {
                return Err(AppError::Validation(
                    "目标实例已被删除，已停止受限文件物化".to_string(),
                ));
            }

            let _lock = instance_locks.try_acquire(&instance_id, "写入已捕获受限资源")?;
            let (domain, file_name) = domain_and_file_from_rel_path(&spec.target_relative_path);

            let mut effective_replace_old = spec.replace_old_relative_path.clone();
            let mut inherited_enabled = spec.target_enabled;
            if spec.is_root
                && effective_replace_old.is_none()
                && let Some(root_mid) = blob.mod_id.as_deref()
                && let Ok(rows) = db
                    .list_instance_files_with_blobs(&instance_id, Some(domain.as_dir_name()))
                    .await
                && let Some(old_row) = rows.iter().find(|r| {
                    !r.file.version_locked
                        && r.file.origin != "modpack"
                        && !r
                            .file
                            .relative_path
                            .eq_ignore_ascii_case(&spec.target_relative_path)
                        && r.blob
                            .mod_id
                            .as_deref()
                            .is_some_and(|m| m.eq_ignore_ascii_case(root_mid))
                })
            {
                effective_replace_old = Some(old_row.file.relative_path.clone());
                inherited_enabled = old_row.file.enabled;
            }

            let collides_with_user_mod = spec.origin == "modpack"
                && blob
                    .mod_id
                    .as_deref()
                    .is_some_and(|m| user_mod_ids.contains(&m.to_ascii_lowercase()));
            let effective_enabled = if collides_with_user_mod {
                false
            } else {
                inherited_enabled
            };

            let running = is_running(&instance_id);
            if running {
                let add_mut = PendingMutation::AddBlob {
                    domain,
                    file_name: file_name.clone(),
                    blob_sha256: blob.sha256.clone(),
                    force_copy: false,
                    origin: spec.origin.clone(),
                };
                core_storage::mutations::enqueue_mutation(&db, &instance_id, &add_mut).await?;
                if !effective_enabled {
                    let disable_mut = PendingMutation::SetEnabled {
                        relative_path: format!("{}/{file_name}", domain.as_dir_name()),
                        enabled: false,
                    };
                    core_storage::mutations::enqueue_mutation(&db, &instance_id, &disable_mut)
                        .await?;
                }
                if let Some(old_rel) = effective_replace_old.as_deref()
                    && !old_rel.eq_ignore_ascii_case(&spec.target_relative_path)
                {
                    let rm_mut = PendingMutation::RemoveFile {
                        relative_path: old_rel.to_string(),
                    };
                    let _ =
                        core_storage::mutations::enqueue_mutation(&db, &instance_id, &rm_mut).await;
                }
                return Ok(());
            }

            apply_add_blob_with_state_now(
                &db,
                &paths,
                &instance_id,
                &game_dir,
                domain,
                &file_name,
                &blob.sha256,
                false,
                &spec.origin,
                effective_enabled,
                None,
            )
            .await?;

            if let Some(old_rel) = effective_replace_old.as_deref()
                && !old_rel.eq_ignore_ascii_case(&spec.target_relative_path)
            {
                if domain == ContentDomain::ShaderPacks {
                    let old_cfg =
                        PathBuf::from(format!("{}.txt", game_dir.join(old_rel).display()));
                    let new_cfg = PathBuf::from(format!(
                        "{}.txt",
                        game_dir.join(&spec.target_relative_path).display()
                    ));
                    if old_cfg.is_file() && !new_cfg.exists() {
                        if let Some(parent) = new_cfg.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        let _ = fs::copy(&old_cfg, &new_cfg);
                    }
                }
                let _ = remove_instance_file(&db, &paths, &instance_id, &game_dir, old_rel, false)
                    .await;
            }
            Ok(())
        })
    })
}
