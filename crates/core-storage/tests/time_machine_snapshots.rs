mod common;

use std::fs;
use std::path::Path;

use core_db::Database;
use core_storage::*;

use common::{
    build_paths_at, create_test_instance, create_test_instance_with_peer_fp, setup_test_env,
    write_synthetic_fabric_mod_jar,
};

/// Snapshot S1 pins blobs (`ON DELETE RESTRICT` blocks aggressive GC), rollback restores deleted
/// Mod + tampered `config/test.toml`, NEVER touches `saves/MyHardcoreWorld/` or `screenshots/`,
/// and deleting all snapshots + refs lets GC cleanly reclaim the unreferenced read-only blob.
#[tokio::test]
async fn snapshot_rollback_restores_mods_and_config_while_preserving_saves_and_blocking_gc() {
    let (dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_tm", "TimeMachine").await;

    let mod_a = dir.path().join("sodium.jar");
    let mod_b = dir.path().join("lithium.jar");
    write_synthetic_fabric_mod_jar(&mod_a, "sodium", "0.5.8", 1024);
    write_synthetic_fabric_mod_jar(&mod_b, "lithium", "0.12.1", 1024);

    import_local_paths_to_instance(
        &db,
        &paths,
        &inst,
        &game_dir,
        vec![mod_a.display().to_string(), mod_b.display().to_string()],
        false,
        None,
    )
    .await
    .expect("import 2 mods");

    fs::create_dir_all(game_dir.join("config")).unwrap();
    fs::write(game_dir.join("config/test.toml"), "render_distance = 16\n").unwrap();
    fs::create_dir_all(game_dir.join("saves/MyHardcoreWorld")).unwrap();
    fs::write(
        game_dir.join("saves/MyHardcoreWorld/level.dat"),
        b"INITIAL_WORLD",
    )
    .unwrap();
    fs::create_dir_all(game_dir.join("screenshots")).unwrap();
    fs::write(game_dir.join("screenshots/2026-12-26.png"), b"PNGDATA").unwrap();

    let s1 = create_instance_snapshot(&db, &paths, &inst, &game_dir, "加装光影前备份", false)
        .await
        .expect("create S1");
    assert_eq!(s1.mod_count, 2);
    assert!(s1.has_config_archive);

    let sodium_sha = db
        .get_instance_file(&inst.id, "mods/sodium.jar")
        .await
        .unwrap()
        .unwrap()
        .blob_sha256;

    remove_instance_file(&db, &paths, &inst.id, &game_dir, "mods/sodium.jar", false)
        .await
        .expect("remove sodium");
    let extra_mod = dir.path().join("broken_shader_mod.jar");
    write_synthetic_fabric_mod_jar(&extra_mod, "broken_mod", "9.9.9", 512);
    import_local_paths_to_instance(
        &db,
        &paths,
        &inst,
        &game_dir,
        vec![extra_mod.display().to_string()],
        false,
        None,
    )
    .await
    .expect("import extra");
    fs::write(game_dir.join("config/test.toml"), "CORRUPTED_CONFIG!!!\n").unwrap();
    fs::write(
        game_dir.join("saves/MyHardcoreWorld/level.dat"),
        b"AFTER_50_HOURS_PROGRESS",
    )
    .unwrap();
    fs::write(
        game_dir.join("saves/MyHardcoreWorld/new_chunk.mca"),
        b"BRAND_NEW_BASE",
    )
    .unwrap();

    let gc_while_pinned = gc_cas_blobs(&db, &paths, 0).await.expect("gc while pinned");
    assert_eq!(gc_while_pinned.deleted_blobs, 0);
    assert!(
        blob_path_for_sha256(&paths.store_dir, &sodium_sha).is_file(),
        "Snapshot-pinned blob MUST NOT be reclaimed by GC!"
    );

    let rb = rollback_instance_snapshot(&db, &paths, &inst, &game_dir, &s1.id, false)
        .await
        .expect("rollback S1");
    assert!(rb.config_restored);
    assert!(rb.saves_untouched);
    assert_eq!(rb.restored_files, 1);
    assert_eq!(rb.removed_files, 1);
    assert_eq!(rb.preserved_files, 1);

    assert!(game_dir.join("mods/sodium.jar").is_file());
    assert!(game_dir.join("mods/lithium.jar").is_file());
    assert!(!game_dir.join("mods/broken_shader_mod.jar").exists());
    assert_eq!(
        fs::read_to_string(game_dir.join("config/test.toml")).unwrap(),
        "render_distance = 16\n"
    );

    assert_eq!(
        fs::read(game_dir.join("saves/MyHardcoreWorld/level.dat")).unwrap(),
        b"AFTER_50_HOURS_PROGRESS"
    );
    assert_eq!(
        fs::read(game_dir.join("saves/MyHardcoreWorld/new_chunk.mca")).unwrap(),
        b"BRAND_NEW_BASE"
    );
    assert_eq!(
        fs::read(game_dir.join("screenshots/2026-12-26.png")).unwrap(),
        b"PNGDATA"
    );

    let snaps = list_instance_snapshots_dtos(&db, &inst.id)
        .await
        .expect("list snaps");
    assert_eq!(snaps.len(), 2);
    for sn in snaps {
        delete_instance_snapshot_and_archive(&db, &inst.id, &sn.id)
            .await
            .expect("del snap");
    }
    let gc_after = gc_cas_blobs(&db, &paths, 0).await.expect("gc after");
    assert_eq!(gc_after.deleted_blobs, 1);
}

#[tokio::test]
async fn auto_snapshots_prune_beyond_15_while_keeping_manual_snapshots() {
    let (_dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_prune", "PruneTest").await;

    fs::create_dir_all(game_dir.join("config")).unwrap();
    fs::write(game_dir.join("config/a.toml"), "v = 1\n").unwrap();

    let manual = create_instance_snapshot(&db, &paths, &inst, &game_dir, "手动永久存档点", false)
        .await
        .expect("manual");
    for i in 0..17u32 {
        let _ = create_instance_snapshot(
            &db,
            &paths,
            &inst,
            &game_dir,
            &format!("[自动保护] 第 {i} 次"),
            false,
        )
        .await
        .expect("auto");
    }

    let snaps = list_instance_snapshots_dtos(&db, &inst.id)
        .await
        .expect("list");
    assert_eq!(snaps.len(), 16);
    assert!(snaps.iter().any(|s| s.id == manual.id && !s.is_auto));
    assert_eq!(snaps.iter().filter(|s| s.is_auto).count(), 15);
}

#[tokio::test]
async fn rollback_to_clean_snapshot_removes_post_snapshot_config_and_kubejs_dirs() {
    let (_dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_clean_tm", "CleanTM").await;

    fs::create_dir_all(game_dir.join("saves/MyWorld")).unwrap();
    fs::write(game_dir.join("saves/MyWorld/level.dat"), b"SAFE_SAVE").unwrap();

    let s_clean = create_instance_snapshot(&db, &paths, &inst, &game_dir, "初始干净快照", false)
        .await
        .expect("clean snap");
    assert!(!s_clean.has_config_archive);

    fs::create_dir_all(game_dir.join("kubejs/server_scripts")).unwrap();
    fs::write(game_dir.join("kubejs/server_scripts/broken.js"), "crash();").unwrap();
    fs::create_dir_all(game_dir.join("config")).unwrap();
    fs::write(game_dir.join("config/bad.toml"), "x = 1").unwrap();

    let rb = rollback_instance_snapshot(&db, &paths, &inst, &game_dir, &s_clean.id, false)
        .await
        .expect("rollback to clean snap");
    assert!(rb.config_restored);
    assert!(rb.saves_untouched);
    assert!(
        !game_dir.join("kubejs").exists(),
        "post-snapshot kubejs/ must be removed when rolling back to clean snapshot"
    );
    assert!(
        !game_dir.join("config").exists(),
        "post-snapshot config/ must be removed when rolling back to clean snapshot"
    );
    assert_eq!(
        fs::read(game_dir.join("saves/MyWorld/level.dat")).unwrap(),
        b"SAFE_SAVE"
    );
}

#[tokio::test]
async fn time_machine_rollback_restores_modpack_meta_and_override_baselines() {
    let (_dir, db, paths) = setup_test_env().await;
    let (mut inst, game_dir) = create_test_instance(&db, &paths, "inst_tm_pack", "TMPack").await;

    let v1_meta =
        r#"{"format":"mrpack","packName":"Demo","packVersion":"1.0.0","updatedAtMs":1000}"#;
    db.update_instance_modpack_meta(&inst.id, Some(v1_meta))
        .await
        .unwrap();
    db.replace_override_baselines(
        &inst.id,
        &[core_db::OverrideBaselineRow {
            instance_id: inst.id.clone(),
            relative_path: "config/pack.toml".to_string(),
            pack_version_id: "1.0.0".to_string(),
            baseline_sha256: "v1_base_hash".to_string(),
            file_size: 16,
            updated_at: 1000,
        }],
    )
    .await
    .unwrap();
    inst.modpack_meta_json = Some(v1_meta.to_string());

    let snap_v1 = create_instance_snapshot(&db, &paths, &inst, &game_dir, "v1.0 基线", false)
        .await
        .unwrap();

    let v2_meta =
        r#"{"format":"mrpack","packName":"Demo","packVersion":"2.0.0","updatedAtMs":2000}"#;
    db.update_instance_modpack_meta(&inst.id, Some(v2_meta))
        .await
        .unwrap();
    db.replace_override_baselines(
        &inst.id,
        &[core_db::OverrideBaselineRow {
            instance_id: inst.id.clone(),
            relative_path: "config/pack.toml".to_string(),
            pack_version_id: "2.0.0".to_string(),
            baseline_sha256: "v2_base_hash".to_string(),
            file_size: 32,
            updated_at: 2000,
        }],
    )
    .await
    .unwrap();

    let inst_v2 = db.get_instance(&inst.id).await.unwrap().unwrap();
    rollback_instance_snapshot(&db, &paths, &inst_v2, &game_dir, &snap_v1.id, false)
        .await
        .unwrap();

    let restored = db.get_instance(&inst.id).await.unwrap().unwrap();
    assert_eq!(restored.modpack_meta_json.as_deref(), Some(v1_meta));
    let restored_baselines = db.list_override_baselines(&inst.id).await.unwrap();
    assert_eq!(restored_baselines.len(), 1);
    assert_eq!(restored_baselines[0].pack_version_id, "1.0.0");
    assert_eq!(restored_baselines[0].baseline_sha256, "v1_base_hash");
}

#[tokio::test]
async fn rollback_to_oldest_15th_auto_snapshot_never_self_prunes_target() {
    let (_dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_15th", "Oldest15th").await;

    fs::create_dir_all(game_dir.join("config")).unwrap();
    fs::write(game_dir.join("config/ver.txt"), "state_0").unwrap();
    let oldest =
        create_instance_snapshot(&db, &paths, &inst, &game_dir, "[自动保护] 第 0 次", false)
            .await
            .expect("snap 0");

    for i in 1..15u32 {
        fs::write(game_dir.join("config/ver.txt"), format!("state_{i}")).unwrap();
        let _ = create_instance_snapshot(
            &db,
            &paths,
            &inst,
            &game_dir,
            &format!("[自动保护] 第 {i} 次"),
            false,
        )
        .await
        .expect("snap i");
    }

    let rb = rollback_instance_snapshot(&db, &paths, &inst, &game_dir, &oldest.id, false)
        .await
        .expect("rolling back to #15 oldest auto-snapshot must succeed");
    assert!(rb.config_restored);
    assert_eq!(
        fs::read_to_string(game_dir.join("config/ver.txt")).unwrap(),
        "state_0"
    );
}

#[tokio::test]
async fn time_machine_rollback_restores_mc_version_and_full_component_stack() {
    let (_dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_comp", "CompTM").await;

    let v1_comps = vec![
        core_db::InstanceComponentRow {
            instance_id: inst.id.clone(),
            component_uid: "net.minecraft".to_string(),
            component_name: "Minecraft".to_string(),
            version: "1.20.1".to_string(),
            priority_order: 0,
            important: true,
            dependency_only: false,
            enabled: true,
            custom_patch_json: None,
        },
        core_db::InstanceComponentRow {
            instance_id: inst.id.clone(),
            component_uid: "org.lwjgl3".to_string(),
            component_name: "LWJGL 3".to_string(),
            version: "3.3.2".to_string(),
            priority_order: -20,
            important: false,
            dependency_only: false,
            enabled: true,
            custom_patch_json: Some(r#"{"uid":"org.lwjgl3","version":"3.3.2"}"#.to_string()),
        },
        core_db::InstanceComponentRow {
            instance_id: inst.id.clone(),
            component_uid: "net.fabricmc.fabric-loader".to_string(),
            component_name: "Fabric Loader".to_string(),
            version: "0.16.10".to_string(),
            priority_order: 30000,
            important: false,
            dependency_only: false,
            enabled: true,
            custom_patch_json: None,
        },
    ];
    db.replace_instance_components(&inst.id, &v1_comps)
        .await
        .unwrap();

    let snap = create_instance_snapshot(&db, &paths, &inst, &game_dir, "组件回滚基线", false)
        .await
        .unwrap();

    db.update_instance_modpack_and_version(&inst.id, "1.21.1", None)
        .await
        .unwrap();
    db.replace_instance_components(
        &inst.id,
        &[
            core_db::InstanceComponentRow {
                instance_id: inst.id.clone(),
                component_uid: "net.minecraft".to_string(),
                component_name: "Minecraft".to_string(),
                version: "1.21.1".to_string(),
                priority_order: 0,
                important: true,
                dependency_only: false,
                enabled: true,
                custom_patch_json: None,
            },
            core_db::InstanceComponentRow {
                instance_id: inst.id.clone(),
                component_uid: "net.neoforged".to_string(),
                component_name: "NeoForge".to_string(),
                version: "21.1.77".to_string(),
                priority_order: 30000,
                important: false,
                dependency_only: false,
                enabled: true,
                custom_patch_json: None,
            },
        ],
    )
    .await
    .unwrap();

    let upgraded = db.get_instance(&inst.id).await.unwrap().unwrap();
    assert_eq!(upgraded.mc_version, "1.21.1");
    assert_eq!(upgraded.primary_loader, "neoforge");

    rollback_instance_snapshot(&db, &paths, &upgraded, &game_dir, &snap.id, false)
        .await
        .unwrap();

    let after = db.get_instance(&inst.id).await.unwrap().unwrap();
    assert_eq!(after.mc_version, "1.20.1");
    assert_eq!(after.primary_loader, "fabric");
    assert_eq!(after.install_stage, "pending_runtime");
    let after_comps = db.list_instance_components(&inst.id).await.unwrap();
    assert_eq!(after_comps.len(), 3);
    let lwjgl = after_comps
        .iter()
        .find(|c| c.component_uid == "org.lwjgl3")
        .expect("custom LWJGL component must be restored");
    assert_eq!(lwjgl.version, "3.3.2");
    assert!(lwjgl.custom_patch_json.is_some());
}

#[tokio::test]
async fn snapshot_stores_relative_archive_path_relocates_legacy_absolute_and_restores_peer_sync_fingerprint()
 {
    let (dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance_with_peer_fp(
        &db,
        &paths,
        "inst_portable",
        "PortableTM",
        Some("peer-sync-fp-v1"),
    )
    .await;

    fs::create_dir_all(game_dir.join("config")).unwrap();
    fs::write(game_dir.join("config/client.toml"), "fov = 90\n").unwrap();

    // 1. Create S1 while peer_sync_fingerprint = "peer-sync-fp-v1"
    let s1 = create_instance_snapshot(&db, &paths, &inst, &game_dir, "便携式快照 v1", false)
        .await
        .expect("create S1");
    let s1_row = db
        .get_instance_snapshot(&inst.id, &s1.id)
        .await
        .unwrap()
        .unwrap();
    let expected_rel = format!("{}/snapshots/{}_config.tar.zst", inst.id, s1.id);
    assert_eq!(
        s1_row.config_archive_path.as_deref(),
        Some(expected_rel.as_str()),
        "config_archive_path MUST be stored relative to paths.instances_dir"
    );

    // Verify `resolve_snapshot_archive_path` resolves BOTH relative paths AND legacy relocated absolute paths
    let legacy_abs = format!(
        "Z:\\OldUSBDrive\\MorphCraft\\launcher_data\\instances\\{}\\snapshots\\{}_config.tar.zst",
        inst.id, s1.id
    );
    let resolved_from_legacy = resolve_snapshot_archive_path(&paths, &inst.id, &legacy_abs);
    assert!(
        resolved_from_legacy.is_file(),
        "legacy relocated absolute path must resolve to existing archive under current instances_dir"
    );

    // 2. Simulate P2P sync mutating `peer_sync_fingerprint` -> "peer-sync-fp-v2" and config -> "fov = 110"
    db.commit_snapshot_rollback_state_with_peer_sync(
        &inst.id,
        &[],
        &[],
        None,
        None,
        Some(Some("peer-sync-fp-v2")),
    )
    .await
    .unwrap();
    fs::write(game_dir.join("config/client.toml"), "fov = 110\n").unwrap();
    assert_eq!(
        db.get_instance(&inst.id)
            .await
            .unwrap()
            .unwrap()
            .peer_sync_fingerprint
            .as_deref(),
        Some("peer-sync-fp-v2")
    );

    // 3. Relocate the entire portable `launcher_data` directory to a brand-new folder and delete the original!
    db.pool().close().await;
    drop(db);
    let relocated_root = dir.path().join("relocated_usb_drive").join("launcher_data");
    fs::create_dir_all(relocated_root.parent().unwrap()).unwrap();
    fs::rename(&paths.data_dir, &relocated_root).expect("relocate launcher_data folder");
    assert!(!Path::new(&paths.data_dir).exists());

    let relocated_paths = build_paths_at(dir.path(), &relocated_root);
    let relocated_db =
        Database::connect_and_migrate(&relocated_paths.db_file, &relocated_paths.backups_dir)
            .await
            .expect("reopen relocated db");
    let relocated_inst = relocated_db.get_instance(&inst.id).await.unwrap().unwrap();
    let relocated_game_dir = relocated_paths
        .instances_dir
        .join(&inst.id)
        .join(".minecraft");

    // 4. Roll back S1 inside the relocated folder: config AND peer_sync_fingerprint MUST both restore!
    let rb = rollback_instance_snapshot(
        &relocated_db,
        &relocated_paths,
        &relocated_inst,
        &relocated_game_dir,
        &s1.id,
        false,
    )
    .await
    .expect("rollback in relocated portable folder");
    assert!(rb.config_restored);
    assert_eq!(
        fs::read_to_string(relocated_game_dir.join("config/client.toml")).unwrap(),
        "fov = 90\n"
    );
    let restored_inst = relocated_db.get_instance(&inst.id).await.unwrap().unwrap();
    assert_eq!(
        restored_inst.peer_sync_fingerprint.as_deref(),
        Some("peer-sync-fp-v1"),
        "Time Machine rollback MUST restore peer_sync_fingerprint!"
    );

    // 5. Deleting S1 removes the relocated physical `.tar.zst` archive cleanly
    let relocated_archive_file =
        resolve_snapshot_archive_path(&relocated_paths, &inst.id, &expected_rel);
    assert!(relocated_archive_file.is_file());
    delete_instance_snapshot_and_archive(&relocated_db, &inst.id, &s1.id)
        .await
        .expect("delete snapshot in relocated folder");
    assert!(
        !relocated_archive_file.exists(),
        "delete_instance_snapshot_and_archive must delete physical .tar.zst via resolve_snapshot_archive_path"
    );
}
