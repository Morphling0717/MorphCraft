mod common;

use std::collections::HashSet;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use core_modplatform::{BlockedDownloadRegistry, BlockedFileSpec, make_instance_capture_callback};
use core_types::InstanceLockManager;
use sha1::{Digest as _, Sha1};

use common::{create_test_instance, setup_test_env, write_synthetic_mod_jar_bytes};

#[tokio::test]
async fn blocked_download_watcher_captures_browser_renamed_copy_and_survives_transient_sharing_violation()
 {
    let (dir, db, paths, _net) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_watch", "1.20.1", "forge").await;

    let watch_dir = dir.path().join("fake_downloads");
    fs::create_dir_all(&watch_dir).unwrap();

    let payload = write_synthetic_mod_jar_bytes("optifine_blocked", "1.20.1", &[], "cf");
    let expected_sha1 = hex::encode(Sha1::digest(&payload));
    let expected_size = payload.len() as u64;

    let registry = BlockedDownloadRegistry::new();
    let locks = InstanceLockManager::new();
    let not_running: Arc<dyn Fn(&str) -> bool + Send + Sync> = Arc::new(|_| false);
    let cb = make_instance_capture_callback(
        db.clone(),
        paths.clone(),
        locks,
        not_running,
        inst.id.clone(),
        game_dir.clone(),
        HashSet::new(),
    );
    let session = registry.start_session(
        db.clone(),
        paths.clone(),
        Some(inst.id.clone()),
        vec![BlockedFileSpec {
            key: "999:888".to_string(),
            project_id: "999".to_string(),
            file_id: "888".to_string(),
            file_name: "OptiFine_1.20.1.jar".to_string(),
            upstream_file_name: "OptiFine_1.20.1.jar".to_string(),
            expected_size,
            expected_sha1: Some(expected_sha1),
            expected_md5: None,
            murmur2: None,
            download_page_url: "https://www.curseforge.com/minecraft/mc-mods/demo/download/888"
                .to_string(),
            target_relative_path: "mods/OptiFine_1.20.1.jar".to_string(),
            origin: "modpack".to_string(),
            target_enabled: true,
            is_root: false,
            replace_old_relative_path: None,
        }],
        vec![watch_dir.clone()],
        Some(cb),
    );

    let crdownload = watch_dir.join("OptiFine_1.20.1 (1).jar.crdownload");
    fs::write(&crdownload, &payload[..payload.len() / 2]).unwrap();

    let renamed = watch_dir.join("OptiFine_1.20.1 (1).jar");
    let renamed_bg = renamed.clone();
    let payload_bg = payload.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(120)).await;
        let _ = fs::remove_file(&crdownload);
        #[cfg(windows)]
        {
            use std::io::Write;
            use std::os::windows::fs::OpenOptionsExt;
            let mut locked_file = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .share_mode(0)
                .open(&renamed_bg)
                .unwrap();
            locked_file.write_all(&payload_bg).unwrap();
            locked_file.flush().unwrap();
            tokio::time::sleep(Duration::from_millis(550)).await;
            drop(locked_file);
        }
        #[cfg(not(windows))]
        {
            fs::write(&renamed_bg, &payload_bg).unwrap();
        }
    });

    let finished = registry
        .wait_until_finished(&session.session_id, Duration::from_secs(8))
        .await
        .expect("session exists");
    assert!(finished.all_captured);
    assert!(game_dir.join("mods/OptiFine_1.20.1.jar").is_file());
    assert!(
        db.get_instance_file(&inst.id, "mods/OptiFine_1.20.1.jar")
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn blocked_watcher_cancels_cleanly_on_instance_delete_without_recreating_directory() {
    let (dir, db, paths, _net) = setup_test_env().await;
    let (inst, game_dir) =
        create_test_instance(&db, &paths, "inst_del_watch", "1.20.1", "forge").await;
    let watch_dir = dir.path().join("watch_del");
    fs::create_dir_all(&watch_dir).unwrap();

    let payload = write_synthetic_mod_jar_bytes("blocked_del", "1.0", &[], "del");
    let sha1 = hex::encode(Sha1::digest(&payload));

    let registry = BlockedDownloadRegistry::new();
    let locks = InstanceLockManager::new();
    let not_running: Arc<dyn Fn(&str) -> bool + Send + Sync> = Arc::new(|_| false);
    let cb = make_instance_capture_callback(
        db.clone(),
        paths.clone(),
        locks,
        not_running,
        inst.id.clone(),
        game_dir,
        HashSet::new(),
    );
    let session = registry.start_session(
        db.clone(),
        paths.clone(),
        Some(inst.id.clone()),
        vec![BlockedFileSpec {
            key: "11:22".to_string(),
            project_id: "11".to_string(),
            file_id: "22".to_string(),
            file_name: "blocked_del.jar".to_string(),
            upstream_file_name: "blocked_del.jar".to_string(),
            expected_size: payload.len() as u64,
            expected_sha1: Some(sha1),
            expected_md5: None,
            murmur2: None,
            download_page_url: "https://www.curseforge.com/minecraft/mc-mods/demo/download/22"
                .to_string(),
            target_relative_path: "mods/blocked_del.jar".to_string(),
            origin: "user".to_string(),
            target_enabled: true,
            is_root: true,
            replace_old_relative_path: None,
        }],
        vec![watch_dir.clone()],
        Some(cb),
    );
    assert!(registry.has_pending_session_for_instance(&inst.id));

    registry.cancel_sessions_for_instance(&inst.id);
    fs::remove_dir_all(paths.instances_dir.join(&inst.id)).unwrap();
    db.delete_instance(&inst.id).await.unwrap();

    fs::write(watch_dir.join("blocked_del.jar"), &payload).unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;

    assert!(registry.get_session_state(&session.session_id).is_none());
    assert!(!paths.instances_dir.join(&inst.id).exists());
}
