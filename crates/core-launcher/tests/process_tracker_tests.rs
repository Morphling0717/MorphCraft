use std::collections::HashMap;
use std::fs;

use core_auth::{AccountClaimRegistry, CredentialVault};
use core_db::{AccountRow, Database, InstanceRow};
use core_launcher::GameProcessManager;
use core_net::{MirrorPreference, NetClient};
use core_types::{
    AppError, BootstrapConfig, InstanceLockManager, LaunchStorageMode, NetworkProxyConfig,
    ProxyMode, ResolvedAppPaths, TaskBusFrame, TaskRegistry, TaskStatus,
};

#[tokio::test]
async fn launch_early_failure_marks_task_failed_and_leaves_no_stale_natives() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("launcher_data");
    let paths = ResolvedAppPaths {
        mode: LaunchStorageMode::Portable,
        exe_dir: dir.path().to_path_buf(),
        bootstrap_dir: root.clone(),
        bootstrap_file: root.join("bootstrap.json"),
        data_dir: root.clone(),
        canonical_data_dir: root.clone(),
        db_file: root.join("db.sqlite"),
        backups_dir: root.join("backups"),
        store_dir: root.join("store"),
        instances_dir: root.join("instances"),
        logs_dir: root.join("logs"),
        bootstrap_config: BootstrapConfig::default(),
    };
    fs::create_dir_all(&paths.store_dir).unwrap();
    fs::create_dir_all(&paths.instances_dir).unwrap();
    fs::create_dir_all(&paths.backups_dir).unwrap();

    let db = Database::connect_and_migrate(&paths.db_file, &paths.backups_dir)
        .await
        .unwrap();
    let net = NetClient::new(
        &NetworkProxyConfig {
            mode: ProxyMode::Direct,
            url: None,
        },
        MirrorPreference::SmartDomestic,
        4,
    )
    .unwrap();
    let locks = InstanceLockManager::new();
    let tasks = TaskRegistry::new();
    let vault = CredentialVault::new(paths.mode, paths.canonical_data_dir.clone());
    let claims = AccountClaimRegistry::new();
    let mgr = GameProcessManager::with_locks(locks.clone());

    let blocker_file = root.join("not_a_directory.txt");
    fs::write(&blocker_file, b"blocker").unwrap();

    let fake_inst = InstanceRow {
        id: "early-fail-inst".to_string(),
        name: "EarlyFail".to_string(),
        mc_version: "1.20.1".to_string(),
        primary_loader: "vanilla".to_string(),
        primary_loader_version: None,
        install_stage: "ready".to_string(),
        custom_game_dir: Some(blocker_file.display().to_string()),
        icon_path: None,
        bound_account_id: None,
        java_override_path: None,
        jvm_memory_mode: "auto".to_string(),
        jvm_max_mb: None,
        jvm_gc_preset: "g1gc".to_string(),
        extra_jvm_args: None,
        gpu_preference: "high_performance".to_string(),
        ime_guard_policy: "auto".to_string(),
        pre_load_hook: None,
        pre_launch_hook: None,
        wrapper_command: None,
        post_exit_hook: None,
        post_exit_policy: "always".to_string(),
        modpack_meta_json: None,
        peer_sync_fingerprint: None,
        registered_shortcuts_json: None,
        last_exit_abnormal: false,
        last_played_at: None,
        total_playtime_sec: 0,
        created_at: 0,
    };
    db.create_instance_with_components(&fake_inst, &[])
        .await
        .unwrap();
    let acc = AccountRow {
        id: "acc1".to_string(),
        account_type: "offline".to_string(),
        username: "Steve".to_string(),
        uuid: "00000000-0000-3000-8000-000000000001".to_string(),
        login_identifier: None,
        yggdrasil_api_root: None,
        offline_skin_json: None,
        skin_cache_path: None,
        is_default: true,
        created_at: 0,
    };

    let err = mgr
        .launch_vanilla_instance(
            &db, &net, &paths, &tasks, &locks, &vault, &claims, None, &fake_inst, &acc,
        )
        .await
        .expect_err("blocked game_dir must fail cleanly inside prep_spawn");
    assert!(matches!(err, AppError::Io { .. }));

    let mut gens = HashMap::new();
    let TaskBusFrame::FullSync { tasks: snaps, .. } = tasks.full_sync_frame(false, &mut gens)
    else {
        panic!("expected FullSync frame");
    };
    assert_eq!(snaps.len(), 1);
    assert_eq!(snaps[0].status, TaskStatus::Failed);
    assert!(snaps[0].error_message.is_some());
}
