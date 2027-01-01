use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use core_db::Database;
use core_modplatform::{IconBackfillReport, backfill_instance_missing_icons};
use core_storage::{ContentDomain, strip_disabled_suffix};
use core_types::{UiErrorPayload, unix_timestamp_ms};
use tauri::{AppHandle, Emitter, State};

use crate::state::{AppState, IconBackfillInflightSlot, IconBackfillWatchResult};

pub const INSTANCE_ICONS_UPDATED_EVENT: &str = "morphcraft://instance-icons-updated";
pub const VISUAL_ASSETS_UPDATED_EVENT: &str = "morphcraft://visual-assets-updated";

fn scan_disk_managed_names(
    game_dir: &Path,
    neg_cached_disk_rels: &HashSet<String>,
) -> HashMap<String, bool> {
    let mut disk_map = HashMap::new();
    for domain in ContentDomain::all() {
        let dir = game_dir.join(domain.as_dir_name());
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };

        let mut raw_files: Vec<(String, bool, String)> = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.file_type().is_symlink() {
                continue;
            }
            let disk_name = entry.file_name().to_string_lossy().to_string();
            if disk_name.starts_with('.') {
                continue;
            }
            let (base_name_ref, enabled) = strip_disabled_suffix(&disk_name);
            if !core_storage::sync::is_managed_filename(domain, base_name_ref) {
                continue;
            }
            let base_name = base_name_ref.to_string();
            let disk_rel = format!("{}/{disk_name}", domain.as_dir_name());
            if neg_cached_disk_rels.contains(&disk_rel) {
                continue;
            }
            raw_files.push((disk_name, enabled, base_name));
        }

        // Enabled entries win case-insensitive collisions, matching `core_storage::sync::scanner`
        raw_files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let mut seen_lower = HashSet::new();
        for (_disk_name, enabled, base_name) in raw_files {
            let logical_rel = format!("{}/{base_name}", domain.as_dir_name());
            if seen_lower.insert(logical_rel.to_ascii_lowercase()) {
                disk_map.insert(logical_rel, enabled);
            }
        }
    }
    disk_map
}

/// Lightweight lock-free read-only probe comparing non-directory managed files in
/// `mods/`, `resourcepacks/`, and `shaderpacks/` against `db.list_instance_files(instance_id)`.
/// Returns `true` ONLY when an unindexed file on disk, externally toggled `.disabled`, or
/// deleted DB record is detected — so normal startups acquire ZERO instance locks!
pub(crate) async fn needs_startup_content_sync(
    db: &Database,
    instance_id: &str,
    game_dir: &Path,
) -> bool {
    let Ok(db_files) = db.list_instance_files(instance_id).await else {
        return false;
    };
    let neg_cached_disk_rels: HashSet<String> = db
        .list_fs_cache_for_instance(instance_id)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|c| c.blob_sha256.is_none() && c.parse_error.is_some())
        .map(|c| c.relative_path)
        .collect();

    let gdir = game_dir.to_path_buf();
    let Ok(disk_map) =
        tokio::task::spawn_blocking(move || scan_disk_managed_names(&gdir, &neg_cached_disk_rels))
            .await
    else {
        return false;
    };

    if disk_map.len() != db_files.len() {
        return true;
    }
    for row in &db_files {
        if disk_map.get(&row.relative_path) != Some(&row.enabled) {
            return true;
        }
    }
    false
}

pub(crate) fn spawn_background_icon_backfill(
    app: Option<AppHandle>,
    state: &Arc<AppState>,
    instance_id: String,
) {
    let st = state.clone();
    tauri::async_runtime::spawn(async move {
        if let Ok(rep) = run_instance_icon_backfill(&st, &instance_id, false).await
            && rep.local_extracted + rep.remote_fetched > 0
            && let Some(handle) = app.as_ref()
        {
            let _ = handle.emit(INSTANCE_ICONS_UPDATED_EVENT, &instance_id);
        }
    });
}

/// Runs icon backfill synchronously up to `budget` before an installation task reports completion,
/// guaranteeing players open a freshly installed modpack with 100% lit-up icons on frame 1.
/// If a slow/offline connection exceeds `budget`, the remainder finishes asynchronously.
pub(crate) async fn preseal_instance_icons_bounded(
    app: Option<&AppHandle>,
    state: &Arc<AppState>,
    instance_id: &str,
    budget: Duration,
) {
    let st = state.clone();
    let iid = instance_id.to_string();
    let app_for_bg = app.cloned();
    let handle = tauri::async_runtime::spawn(async move {
        let res = run_instance_icon_backfill(&st, &iid, false).await;
        if let Ok(ref rep) = res
            && rep.local_extracted + rep.remote_fetched > 0
            && let Some(h) = app_for_bg.as_ref()
        {
            let _ = h.emit(INSTANCE_ICONS_UPDATED_EVENT, &iid);
        }
        res
    });

    let _ = tokio::time::timeout(budget, handle).await;
}

pub(crate) async fn run_instance_icon_backfill(
    state: &Arc<AppState>,
    instance_id: &str,
    force_retry: bool,
) -> Result<IconBackfillReport, UiErrorPayload> {
    const TRANSIENT_COOLDOWN_MS: u64 = 10 * 60 * 1000;

    loop {
        let mut existing_inflight = None;
        let mut completion_tx = None;
        {
            let mut inflight = state.icon_backfill_inflight.lock();
            if let Some((was_forced, rx)) = inflight.get(instance_id) {
                existing_inflight = Some((*was_forced, rx.clone()));
            } else {
                if !force_retry {
                    let now_ms = unix_timestamp_ms();
                    let cooling = state
                        .icon_backfill_cooldown_ms
                        .lock()
                        .get(instance_id)
                        .is_some_and(|&until| now_ms < until);
                    if cooling {
                        return Ok(IconBackfillReport::default());
                    }
                }
                let (tx, rx) = tokio::sync::watch::channel::<Option<IconBackfillWatchResult>>(None);
                inflight.insert(instance_id.to_string(), (force_retry, rx));
                completion_tx = Some(tx);
            }
        }

        // Coalesce with an already-running backfill and return its real report; if this caller
        // explicitly requested `force_retry == true` while the in-flight run was non-forced,
        // wait for the non-forced run to finish and immediately follow up with the forced pass!
        if let Some((was_forced, mut rx)) = existing_inflight {
            let shared_res = match rx
                .wait_for(Option::is_some)
                .await
                .ok()
                .and_then(|g| g.clone())
            {
                Some(Ok(rep)) => Ok(rep),
                Some(Err(err)) => Err(*err),
                None => Ok(IconBackfillReport::default()),
            };
            if force_retry && !was_forced {
                continue;
            }
            return shared_res;
        }

        struct InflightGuard<'a> {
            map: &'a parking_lot::Mutex<HashMap<String, IconBackfillInflightSlot>>,
            key: String,
            tx: Option<tokio::sync::watch::Sender<Option<IconBackfillWatchResult>>>,
            outcome: Option<IconBackfillWatchResult>,
        }
        impl Drop for InflightGuard<'_> {
            fn drop(&mut self) {
                self.map.lock().remove(&self.key);
                if let Some(tx) = self.tx.take() {
                    let msg = match self.outcome.take() {
                        Some(r) => r,
                        None => Ok(IconBackfillReport::default()),
                    };
                    let _ = tx.send(Some(msg));
                }
            }
        }
        let mut guard = InflightGuard {
            map: &state.icon_backfill_inflight,
            key: instance_id.to_string(),
            tx: completion_tx,
            outcome: None,
        };

        let cf_key = state
            .secrets
            .read()
            .curseforge_api_key()
            .map(ToString::to_string);

        let res = Box::pin(backfill_instance_missing_icons(
            &state.db,
            &state.paths,
            &state.net,
            cf_key,
            instance_id,
            force_retry,
        ))
        .await
        .map_err(UiErrorPayload::from);

        if let Ok(ref rep) = res {
            if rep.local_extracted + rep.remote_fetched > 0 {
                state.visuals.media_summaries.invalidate(instance_id);
            }
            if rep.remaining_missing > 0 {
                state.icon_backfill_cooldown_ms.lock().insert(
                    instance_id.to_string(),
                    unix_timestamp_ms() + TRANSIENT_COOLDOWN_MS,
                );
            } else {
                state.icon_backfill_cooldown_ms.lock().remove(instance_id);
            }
        }

        guard.outcome = Some(res.clone().map_err(Box::new));
        return res;
    }
}

#[tauri::command]
pub async fn backfill_instance_icons_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    force_retry: bool,
) -> Result<IconBackfillReport, UiErrorPayload> {
    run_instance_icon_backfill(&state, &instance_id, force_retry).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_db::{CasBlobRow, InstanceFileRow};
    use core_installer::create_vanilla_instance_record;
    use core_launcher::resolve_game_dir;
    use core_types::{BootstrapConfig, LaunchStorageMode, ResolvedAppPaths};

    fn dummy_paths(root: &Path) -> ResolvedAppPaths {
        ResolvedAppPaths {
            mode: LaunchStorageMode::Portable,
            exe_dir: root.to_path_buf(),
            bootstrap_dir: root.to_path_buf(),
            bootstrap_file: root.join("bootstrap.json"),
            data_dir: root.to_path_buf(),
            canonical_data_dir: root.to_path_buf(),
            db_file: root.join("db.sqlite"),
            logs_dir: root.join("logs"),
            backups_dir: root.join("backups"),
            store_dir: root.join("store"),
            instances_dir: root.join("instances"),
            bootstrap_config: BootstrapConfig::default(),
        }
    }

    #[tokio::test]
    async fn startup_sync_probe_skips_clean_instances_and_detects_external_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = dummy_paths(tmp.path());
        let db = Database::connect_and_migrate(&paths.db_file, &paths.backups_dir)
            .await
            .unwrap();
        let inst = create_vanilla_instance_record(&db, &paths, "CleanBoot", "1.21.4")
            .await
            .unwrap();
        let game_dir = resolve_game_dir(&paths, &inst);
        let mods_dir = game_dir.join("mods");
        fs::create_dir_all(&mods_dir).unwrap();

        // 1. Empty mods/ + 0 DB rows -> zero sync needed
        assert!(!needs_startup_content_sync(&db, &inst.id, &game_dir).await);

        // 2. External mod dropped -> sync needed
        let mod_file = mods_dir.join("sodium.jar");
        fs::write(&mod_file, b"jar").unwrap();
        assert!(needs_startup_content_sync(&db, &inst.id, &game_dir).await);

        // 3. Indexed in DB -> zero sync needed
        let sha256 = "3333333333333333333333333333333333333333333333333333333333333333";
        db.upsert_cas_blob(&CasBlobRow {
            sha256: sha256.to_string(),
            sha1: "4444444444444444444444444444444444444444".to_string(),
            murmur2_fingerprint: None,
            file_size: 3,
            resource_type: "mod".to_string(),
            mod_id: Some("sodium".to_string()),
            mod_name: Some("Sodium".to_string()),
            mod_version: Some("0.6.0".to_string()),
            loader_flags: Some("fabric".to_string()),
            provided_mod_ids_json: None,
            mixin_configs_json: None,
            max_class_major: None,
            icon_sha1: None,
            upstream_source: None,
            upstream_project_id: None,
            upstream_file_id: None,
            created_at: 1,
        })
        .await
        .unwrap();
        db.upsert_instance_file(&InstanceFileRow {
            instance_id: inst.id.clone(),
            relative_path: "mods/sodium.jar".to_string(),
            blob_sha256: sha256.to_string(),
            link_mode: "hardlink".to_string(),
            enabled: true,
            origin: "local_sync".to_string(),
            version_locked: false,
            updated_at: 1,
        })
        .await
        .unwrap();
        assert!(!needs_startup_content_sync(&db, &inst.id, &game_dir).await);

        // 4. External deletion -> sync needed
        fs::remove_file(&mod_file).unwrap();
        assert!(needs_startup_content_sync(&db, &inst.id, &game_dir).await);
    }
}
