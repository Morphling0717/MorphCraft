mod common;

use std::fs::{self, File};
use std::io::Write;
use std::sync::Arc;

use core_db::{InstallJobRow, OverrideBaselineRow};
use core_modplatform::{
    BlockedDownloadRegistry, ExecuteModpackUpdateReq, InstallModpackReq, InstallModpackSource,
    ModpackOverrideDiffKind, PreviewModpackUpdateReq, execute_modpack_in_place_update,
    install_modpack_as_instance, preview_modpack_update,
};
use core_storage::{
    blob_path_for_sha256, gc_cas_blobs, import_local_paths_to_instance, ingest_file_into_cas,
    list_instance_snapshots_dtos,
};
use core_types::{InstanceLockManager, unix_timestamp_ms};
use zip::write::SimpleFileOptions;

use common::{
    create_test_instance, setup_test_env, write_synthetic_mod_jar_bytes, write_synthetic_shader_zip,
};

#[tokio::test]
async fn three_way_in_place_modpack_update_preserves_user_mods_saves_locked_items_disabled_state_and_user_modified_configs()
 {
    let (dir, db, paths, net) = setup_test_env().await;
    let registry = BlockedDownloadRegistry::new();

    let v1_path = dir.path().join("awesome_pack_v1.mrpack");
    {
        let f = File::create(&v1_path).unwrap();
        let mut w = zip::ZipWriter::new(f);
        let idx = r#"{"formatVersion":1,"game":"minecraft","versionId":"1.0.0","name":"AwesomePack","dependencies":{"minecraft":"1.20.1","fabric-loader":"0.16.10"},"files":[]}"#;
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(idx.as_bytes()).unwrap();

        w.start_file("overrides/mods/mod_a-1.0.jar", SimpleFileOptions::default())
            .unwrap();
        w.write_all(&write_synthetic_mod_jar_bytes("mod_a", "1.0.0", &[], "v1"))
            .unwrap();
        w.start_file("overrides/mods/mod_b-1.0.jar", SimpleFileOptions::default())
            .unwrap();
        w.write_all(&write_synthetic_mod_jar_bytes("mod_b", "1.0.0", &[], "v1"))
            .unwrap();
        w.start_file("overrides/mods/mod_c-1.0.jar", SimpleFileOptions::default())
            .unwrap();
        w.write_all(&write_synthetic_mod_jar_bytes("mod_c", "1.0.0", &[], "v1"))
            .unwrap();

        w.start_file("overrides/config/pack.toml", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"difficulty = 'normal'\npack_ver = 1\n")
            .unwrap();
        w.start_file(
            "overrides/config/unchanged.toml",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"hud_scale = 1.0\n").unwrap();
        w.start_file(
            "overrides/config/fast_forward.toml",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"recipe_ver = 1\n").unwrap();
        w.start_file(
            "overrides/config/removed_untouched.toml",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"old_default = true\n").unwrap();
        w.start_file(
            "overrides/config/removed_edited.toml",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"custom_key = 'base'\n").unwrap();
        w.start_file("overrides/options.txt", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"lang:zh_cn\nfov:0.0\n").unwrap();
        w.finish().unwrap();
    }

    let locks = InstanceLockManager::new();
    let not_running: Arc<dyn Fn(&str) -> bool + Send + Sync> = Arc::new(|_| false);
    let installed = install_modpack_as_instance(
        &db,
        &paths,
        &net,
        &registry,
        &locks,
        not_running.clone(),
        None,
        &InstallModpackReq {
            source: InstallModpackSource::LocalArchive {
                archive_path: v1_path.display().to_string(),
            },
            instance_name: Some("AwesomePack Survival".to_string()),
            selected_optional_paths: None,
            auto_prepare_runtime: false,
        },
        None,
    )
    .await
    .expect("install v1.0");
    assert_eq!(installed.installed_cas_files, 3);

    let inst = db
        .get_instance(&installed.instance_id)
        .await
        .unwrap()
        .unwrap();
    let game_dir = paths.instances_dir.join(&inst.id).join(".minecraft");

    let mut user_paths = Vec::new();
    for i in 1..=3u32 {
        let p = dir.path().join(format!("user_helper_{i}.jar"));
        fs::write(
            &p,
            write_synthetic_mod_jar_bytes(&format!("user_helper_{i}"), "1.0.0", &[], "usr"),
        )
        .unwrap();
        user_paths.push(p.display().to_string());
    }
    let shader_path = dir.path().join("complementary_user.zip");
    write_synthetic_shader_zip(&shader_path, "Complementary");
    user_paths.push(shader_path.display().to_string());
    import_local_paths_to_instance(&db, &paths, &inst, &game_dir, user_paths, false, None)
        .await
        .expect("import user content");

    core_storage::toggle_instance_file(
        &db,
        &paths,
        &inst.id,
        &game_dir,
        "mods/mod_a-1.0.jar",
        false,
        false,
    )
    .await
    .expect("disable mod_a");

    assert!(
        db.set_instance_file_version_locked(
            &inst.id,
            "mods/mod_b-1.0.jar",
            true,
            unix_timestamp_ms() as i64
        )
        .await
        .unwrap()
    );

    fs::write(
        game_dir.join("config/unchanged.toml"),
        b"hud_scale = 2.5 # player custom!\n",
    )
    .unwrap();
    fs::write(
        game_dir.join("config/pack.toml"),
        b"difficulty = 'hard' # player conflict!\n",
    )
    .unwrap();
    fs::write(
        game_dir.join("config/removed_edited.toml"),
        b"custom_key = 'my_precious'\n",
    )
    .unwrap();
    fs::write(
        game_dir.join("options.txt"),
        b"lang:zh_cn\nfov:1.0\nkey_jump:32\n",
    )
    .unwrap();

    fs::create_dir_all(game_dir.join("saves/MyHardcoreWorld")).unwrap();
    fs::write(
        game_dir.join("saves/MyHardcoreWorld/level.dat"),
        b"100_HOURS_WORLD",
    )
    .unwrap();
    fs::create_dir_all(game_dir.join("screenshots")).unwrap();
    fs::write(game_dir.join("screenshots/epic.png"), b"EPIC_SCREENSHOT").unwrap();

    let v2_path = dir.path().join("awesome_pack_v2.mrpack");
    {
        let f = File::create(&v2_path).unwrap();
        let mut w = zip::ZipWriter::new(f);
        let idx = r#"{"formatVersion":1,"game":"minecraft","versionId":"2.0.0","name":"AwesomePack","dependencies":{"minecraft":"1.20.1","fabric-loader":"0.16.14"},"files":[]}"#;
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(idx.as_bytes()).unwrap();

        w.start_file("overrides/mods/mod_a-2.0.jar", SimpleFileOptions::default())
            .unwrap();
        w.write_all(&write_synthetic_mod_jar_bytes("mod_a", "2.0.0", &[], "v2"))
            .unwrap();
        w.start_file("overrides/mods/mod_b-2.0.jar", SimpleFileOptions::default())
            .unwrap();
        w.write_all(&write_synthetic_mod_jar_bytes("mod_b", "2.0.0", &[], "v2"))
            .unwrap();
        w.start_file("overrides/mods/mod_d-1.0.jar", SimpleFileOptions::default())
            .unwrap();
        w.write_all(&write_synthetic_mod_jar_bytes("mod_d", "1.0.0", &[], "v2"))
            .unwrap();

        w.start_file("overrides/config/pack.toml", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"difficulty = 'normal'\npack_ver = 2\nnew_required_key = true\n")
            .unwrap();
        w.start_file(
            "overrides/config/unchanged.toml",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"hud_scale = 1.0\n").unwrap();
        w.start_file(
            "overrides/config/fast_forward.toml",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"recipe_ver = 2\n").unwrap();
        w.start_file("overrides/options.txt", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"lang:zh_cn\nfov:0.25\n").unwrap();
        w.start_file(
            "overrides/saves/ShouldNeverOverwrite/level.dat",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"OVERWRITE_ATTEMPT").unwrap();
        w.finish().unwrap();
    }

    let plan = preview_modpack_update(
        &db,
        &paths,
        &net,
        None,
        &PreviewModpackUpdateReq {
            instance_id: inst.id.clone(),
            source: InstallModpackSource::LocalArchive {
                archive_path: v2_path.display().to_string(),
            },
            selected_optional_paths: None,
        },
    )
    .await
    .expect("preview update");
    assert_eq!(plan.user_files_preserved, 4);
    assert_eq!(plan.locked_files_preserved, 1);
    assert!(plan.saves_protected);
    assert_eq!(plan.overrides_conflicts.len(), 2);

    let res = execute_modpack_in_place_update(
        &db,
        &paths,
        &net,
        &registry,
        &locks,
        not_running,
        None,
        &ExecuteModpackUpdateReq {
            instance_id: inst.id.clone(),
            source: InstallModpackSource::LocalArchive {
                archive_path: v2_path.display().to_string(),
            },
            selected_optional_paths: None,
            auto_prepare_runtime: false,
        },
        false,
        None,
    )
    .await
    .expect("execute update");

    assert_eq!(res.applied_version, "2.0.0");
    assert!(res.saves_untouched);
    assert_eq!(res.user_files_preserved, 4);
    assert_eq!(res.locked_files_preserved, 1);
    assert_eq!(res.disabled_states_preserved, 1);

    let snaps = list_instance_snapshots_dtos(&db, &inst.id).await.unwrap();
    assert!(
        snaps
            .iter()
            .any(|s| s.id == res.backup_snapshot_id && s.trigger_reason.contains("1.0.0 -> 2.0.0"))
    );

    for i in 1..=3u32 {
        assert!(game_dir.join(format!("mods/user_helper_{i}.jar")).is_file());
    }
    assert!(
        game_dir
            .join("shaderpacks/complementary_user.zip")
            .is_file()
    );
    assert_eq!(
        fs::read(game_dir.join("saves/MyHardcoreWorld/level.dat")).unwrap(),
        b"100_HOURS_WORLD"
    );
    assert_eq!(
        fs::read(game_dir.join("screenshots/epic.png")).unwrap(),
        b"EPIC_SCREENSHOT"
    );
    assert!(!game_dir.join("saves/ShouldNeverOverwrite").exists());

    assert!(game_dir.join("mods/mod_b-1.0.jar").is_file());
    assert!(!game_dir.join("mods/mod_b-2.0.jar").exists());
    assert!(!game_dir.join("mods/mod_a-1.0.jar.disabled").exists());
    assert!(game_dir.join("mods/mod_a-2.0.jar.disabled").is_file());
    assert!(!game_dir.join("mods/mod_a-2.0.jar").exists());
    assert!(!game_dir.join("mods/mod_c-1.0.jar").exists());
    assert!(game_dir.join("mods/mod_d-1.0.jar").is_file());

    let mod_d_row = db
        .get_instance_file(&inst.id, "mods/mod_d-1.0.jar")
        .await
        .unwrap()
        .unwrap();
    assert!(
        fs::metadata(blob_path_for_sha256(
            &paths.store_dir,
            &mod_d_row.blob_sha256
        ))
        .unwrap()
        .permissions()
        .readonly()
    );

    assert_eq!(
        fs::read_to_string(game_dir.join("config/unchanged.toml")).unwrap(),
        "hud_scale = 2.5 # player custom!\n"
    );
    assert_eq!(
        fs::read_to_string(game_dir.join("config/fast_forward.toml")).unwrap(),
        "recipe_ver = 2\n"
    );
    assert!(!game_dir.join("config/removed_untouched.toml").exists());
    assert_eq!(
        fs::read_to_string(game_dir.join("config/removed_edited.toml")).unwrap(),
        "custom_key = 'my_precious'\n"
    );
    assert_eq!(
        fs::read_to_string(game_dir.join("config/pack.toml")).unwrap(),
        "difficulty = 'normal'\npack_ver = 2\nnew_required_key = true\n"
    );
    assert_eq!(
        fs::read_to_string(game_dir.join("config/pack.toml.user.bak")).unwrap(),
        "difficulty = 'hard' # player conflict!\n"
    );
    assert_eq!(
        fs::read_to_string(game_dir.join("options.txt")).unwrap(),
        "lang:zh_cn\nfov:1.0\nkey_jump:32\n"
    );
    assert_eq!(
        fs::read_to_string(game_dir.join("options.txt.pack-new")).unwrap(),
        "lang:zh_cn\nfov:0.25\n"
    );
}

#[tokio::test]
async fn in_place_update_disables_incoming_modpack_copy_when_user_already_installed_same_mod_id() {
    let (dir, db, paths, net) = setup_test_env().await;
    let registry = BlockedDownloadRegistry::new();

    let v1_path = dir.path().join("clash_v1.mrpack");
    {
        let f = File::create(&v1_path).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"formatVersion":1,"game":"minecraft","versionId":"1.0","name":"ClashPack","dependencies":{"minecraft":"1.20.1","fabric-loader":"0.16.10"},"files":[]}"#).unwrap();
        w.finish().unwrap();
    }

    let locks = InstanceLockManager::new();
    let not_running: Arc<dyn Fn(&str) -> bool + Send + Sync> = Arc::new(|_| false);
    let inst_res = install_modpack_as_instance(
        &db,
        &paths,
        &net,
        &registry,
        &locks,
        not_running.clone(),
        None,
        &InstallModpackReq {
            source: InstallModpackSource::LocalArchive {
                archive_path: v1_path.display().to_string(),
            },
            instance_name: Some("ClashTest".to_string()),
            selected_optional_paths: None,
            auto_prepare_runtime: false,
        },
        None,
    )
    .await
    .unwrap();
    let inst = db
        .get_instance(&inst_res.instance_id)
        .await
        .unwrap()
        .unwrap();
    let game_dir = paths.instances_dir.join(&inst.id).join(".minecraft");

    let user_sodium = dir.path().join("sodium-user-0.5.11.jar");
    fs::write(
        &user_sodium,
        write_synthetic_mod_jar_bytes("sodium", "0.5.11", &[], "user_newer"),
    )
    .unwrap();
    import_local_paths_to_instance(
        &db,
        &paths,
        &inst,
        &game_dir,
        vec![user_sodium.display().to_string()],
        false,
        None,
    )
    .await
    .unwrap();

    let v2_path = dir.path().join("clash_v2.mrpack");
    {
        let f = File::create(&v2_path).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"formatVersion":1,"game":"minecraft","versionId":"2.0","name":"ClashPack","dependencies":{"minecraft":"1.20.1","fabric-loader":"0.16.10"},"files":[]}"#).unwrap();
        w.start_file(
            "overrides/mods/sodium-pack-0.5.8.jar",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(&write_synthetic_mod_jar_bytes(
            "sodium",
            "0.5.8",
            &[],
            "pack_older",
        ))
        .unwrap();
        w.finish().unwrap();
    }

    let upd = execute_modpack_in_place_update(
        &db,
        &paths,
        &net,
        &registry,
        &locks,
        not_running,
        None,
        &ExecuteModpackUpdateReq {
            instance_id: inst.id.clone(),
            source: InstallModpackSource::LocalArchive {
                archive_path: v2_path.display().to_string(),
            },
            selected_optional_paths: None,
            auto_prepare_runtime: false,
        },
        false,
        None,
    )
    .await
    .unwrap();

    assert!(game_dir.join("mods/sodium-user-0.5.11.jar").is_file());
    assert!(
        game_dir
            .join("mods/sodium-pack-0.5.8.jar.disabled")
            .is_file()
    );
    assert!(!game_dir.join("mods/sodium-pack-0.5.8.jar").exists());
    assert!(upd.warnings.iter().any(|w| w.contains("sodium")));
}

#[tokio::test]
async fn in_place_update_clears_stale_l3_patch_invalidates_root_install_lock_and_previews_remote_config_conflicts()
 {
    let (dir, db, paths, net) = setup_test_env().await;
    let registry = BlockedDownloadRegistry::new();
    let locks = InstanceLockManager::new();
    let not_running: Arc<dyn Fn(&str) -> bool + Send + Sync> = Arc::new(|_| false);

    let v1 = dir.path().join("l3_v1.mrpack");
    {
        let f = File::create(&v1).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"formatVersion":1,"game":"minecraft","versionId":"1.0","name":"L3Pack","dependencies":{"minecraft":"1.20.1","fabric-loader":"0.16.10"},"files":[]}"#).unwrap();
        w.start_file(
            "overrides/mods/locked_mod-1.0.jar",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(&write_synthetic_mod_jar_bytes(
            "locked_mod",
            "1.0",
            &[],
            "v1",
        ))
        .unwrap();
        w.finish().unwrap();
    }

    let res = install_modpack_as_instance(
        &db,
        &paths,
        &net,
        &registry,
        &locks,
        not_running.clone(),
        None,
        &InstallModpackReq {
            source: InstallModpackSource::LocalArchive {
                archive_path: v1.display().to_string(),
            },
            instance_name: Some("L3Test".to_string()),
            selected_optional_paths: None,
            auto_prepare_runtime: false,
        },
        None,
    )
    .await
    .unwrap();

    let inst = db.get_instance(&res.instance_id).await.unwrap().unwrap();
    assert_eq!(inst.install_stage, "pending_runtime");

    // Simulate an existing `.install-lock.json` at `instances/<id>/.install-lock.json` (actual lock path!)
    let root_lock = paths
        .instances_dir
        .join(&inst.id)
        .join(".install-lock.json");
    fs::write(&root_lock, b"{}").unwrap();

    // Seed a baseline for a remote non-CAS config file (`config/remote_cfg.toml`) and modify it locally!
    let game_dir = paths.instances_dir.join(&inst.id).join(".minecraft");
    fs::create_dir_all(game_dir.join("config")).unwrap();
    fs::write(
        game_dir.join("config/remote_cfg.toml"),
        b"player_edited = true\n",
    )
    .unwrap();
    db.replace_override_baselines(
        &inst.id,
        &[OverrideBaselineRow {
            instance_id: inst.id.clone(),
            relative_path: "config/remote_cfg.toml".to_string(),
            pack_version_id: "1.0".to_string(),
            baseline_sha256: "0000000000000000000000000000000000000000000000000000000000000000"
                .to_string(),
            file_size: 10,
            updated_at: 1000,
        }],
    )
    .await
    .unwrap();

    db.update_instance_component_custom_patch(
        &inst.id,
        "net.fabricmc.fabric-loader",
        Some(r#"{"uid":"net.fabricmc.fabric-loader","name":"Fabric","version":"0.16.10","priorityOrder":100}"#),
    )
    .await
    .unwrap();
    db.set_instance_file_version_locked(&inst.id, "mods/locked_mod-1.0.jar", true, 1000)
        .await
        .unwrap();

    // Build v2.0 with an incoming remote non-CAS config (`config/remote_cfg.toml`) to verify preview conflict detection
    let v2_preview = dir.path().join("l3_v2_preview.mrpack");
    {
        let f = File::create(&v2_preview).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"formatVersion":1,"game":"minecraft","versionId":"2.0","name":"L3Pack","dependencies":{"minecraft":"1.20.1","fabric-loader":"0.16.14"},"files":[{"path":"mods/opt_mod.jar","hashes":{},"env":{"client":"optional"},"downloads":["https://cdn.modrinth.com/data/opt/versions/1/opt.jar"],"fileSize":10},{"path":"config/remote_cfg.toml","hashes":{},"downloads":["https://cdn.modrinth.com/data/cfg/versions/1/remote_cfg.toml"],"fileSize":16}]}"#).unwrap();
        w.start_file(
            "overrides/mods/locked_mod-2.0.jar",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(&write_synthetic_mod_jar_bytes(
            "locked_mod",
            "2.0",
            &[],
            "v2",
        ))
        .unwrap();
        w.finish().unwrap();
    }

    let plan = preview_modpack_update(
        &db,
        &paths,
        &net,
        None,
        &PreviewModpackUpdateReq {
            instance_id: inst.id.clone(),
            source: InstallModpackSource::LocalArchive {
                archive_path: v2_preview.display().to_string(),
            },
            selected_optional_paths: Some(Vec::new()),
        },
    )
    .await
    .unwrap();
    assert_eq!(plan.mods_to_add, 0);
    assert_eq!(plan.locked_files_preserved, 1);
    assert_eq!(
        plan.overrides_removed, 0,
        "incoming remote non-CAS config MUST NOT be falsely counted as removed!"
    );
    assert!(
        plan.overrides_conflicts.iter().any(|c| {
            c.relative_path == "config/remote_cfg.toml"
                && c.action == ModpackOverrideDiffKind::ConflictBackupUserAndApplyNew
        }),
        "edited remote non-CAS config MUST be flagged as ConflictBackupUserAndApplyNew in preview!"
    );

    // Execute offline v2.0 archive (without network remote config URL) to verify L3 patch clear + root install-lock invalidation
    let v2_exec = dir.path().join("l3_v2_exec.mrpack");
    {
        let f = File::create(&v2_exec).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"formatVersion":1,"game":"minecraft","versionId":"2.0","name":"L3Pack","dependencies":{"minecraft":"1.20.1","fabric-loader":"0.16.14"},"files":[]}"#).unwrap();
        w.start_file(
            "overrides/mods/locked_mod-2.0.jar",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(&write_synthetic_mod_jar_bytes(
            "locked_mod",
            "2.0",
            &[],
            "v2",
        ))
        .unwrap();
        w.finish().unwrap();
    }

    let upd = execute_modpack_in_place_update(
        &db,
        &paths,
        &net,
        &registry,
        &locks,
        not_running,
        None,
        &ExecuteModpackUpdateReq {
            instance_id: inst.id.clone(),
            source: InstallModpackSource::LocalArchive {
                archive_path: v2_exec.display().to_string(),
            },
            selected_optional_paths: Some(Vec::new()),
            auto_prepare_runtime: false,
        },
        false,
        None,
    )
    .await
    .unwrap();

    assert!(upd.warnings.iter().any(|w| w.contains("自定义配置")));
    assert!(
        !root_lock.exists(),
        "instances/<id>/.install-lock.json MUST be invalidated when loader/MC components change!"
    );
    let comps = db.list_instance_components(&inst.id).await.unwrap();
    let fabric = comps
        .iter()
        .find(|c| c.component_uid == "net.fabricmc.fabric-loader")
        .unwrap();
    assert_eq!(fabric.version, "0.16.14");
    assert!(fabric.custom_patch_json.is_none());
}

#[tokio::test]
async fn three_way_update_case_only_override_rename_preserves_file_without_deletion() {
    let (dir, db, paths, net) = setup_test_env().await;
    let registry = BlockedDownloadRegistry::new();
    let locks = InstanceLockManager::new();
    let not_running: Arc<dyn Fn(&str) -> bool + Send + Sync> = Arc::new(|_| false);

    let v1_path = dir.path().join("case_v1.mrpack");
    {
        let f = File::create(&v1_path).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"formatVersion":1,"game":"minecraft","versionId":"1.0","name":"CasePack","dependencies":{"minecraft":"1.20.1","fabric-loader":"0.16.10"},"files":[]}"#).unwrap();
        w.start_file("overrides/config/recipes.js", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"console.log('same-content');\n").unwrap();
        w.start_file("overrides/config/tweaks.toml", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"rate = 1\n").unwrap();
        w.finish().unwrap();
    }

    let inst_res = install_modpack_as_instance(
        &db,
        &paths,
        &net,
        &registry,
        &locks,
        not_running.clone(),
        None,
        &InstallModpackReq {
            source: InstallModpackSource::LocalArchive {
                archive_path: v1_path.display().to_string(),
            },
            instance_name: Some("CasePackInst".to_string()),
            selected_optional_paths: None,
            auto_prepare_runtime: false,
        },
        None,
    )
    .await
    .unwrap();
    let game_dir = paths
        .instances_dir
        .join(&inst_res.instance_id)
        .join(".minecraft");

    fs::write(game_dir.join("config/tweaks.toml"), b"rate = 99\n").unwrap();

    let v2_path = dir.path().join("case_v2.mrpack");
    {
        let f = File::create(&v2_path).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"formatVersion":1,"game":"minecraft","versionId":"2.0","name":"CasePack","dependencies":{"minecraft":"1.20.1","fabric-loader":"0.16.10"},"files":[]}"#).unwrap();
        w.start_file("overrides/config/Recipes.js", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"console.log('same-content');\n").unwrap();
        w.start_file("overrides/config/Tweaks.toml", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"rate = 1\n").unwrap();
        w.finish().unwrap();
    }

    let _upd = execute_modpack_in_place_update(
        &db,
        &paths,
        &net,
        &registry,
        &locks,
        not_running,
        None,
        &ExecuteModpackUpdateReq {
            instance_id: inst_res.instance_id.clone(),
            source: InstallModpackSource::LocalArchive {
                archive_path: v2_path.display().to_string(),
            },
            selected_optional_paths: None,
            auto_prepare_runtime: false,
        },
        false,
        None,
    )
    .await
    .unwrap();

    assert!(game_dir.join("config/Recipes.js").is_file());
    assert_eq!(
        fs::read_to_string(game_dir.join("config/Recipes.js")).unwrap(),
        "console.log('same-content');\n"
    );
    assert!(game_dir.join("config/Tweaks.toml").is_file());
    assert_eq!(
        fs::read_to_string(game_dir.join("config/Tweaks.toml")).unwrap(),
        "rate = 99\n"
    );
}

#[tokio::test]
async fn override_baselines_install_job_blob_pins_and_uri_cache_obey_gc_safety() {
    let (dir, db, paths, _net) = setup_test_env().await;
    let (inst, _gdir) = create_test_instance(&db, &paths, "inst_dao", "1.21.1", "neoforge").await;

    let sample = dir.path().join("sample.jar");
    fs::write(
        &sample,
        write_synthetic_mod_jar_bytes("dao_mod", "1.0", &[], "dao"),
    )
    .unwrap();
    let (blob, _) = ingest_file_into_cas(
        &db,
        &paths,
        &sample,
        core_storage::ParsedBlobMetadata {
            resource_type: "mod".to_string(),
            mod_id: Some("dao_mod".to_string()),
            ..Default::default()
        },
        "modrinth",
    )
    .await
    .unwrap();

    let uri = "https://cdn.modrinth.com/data/demo/versions/1/dao_mod.jar";
    db.upsert_cas_blob_uri(uri, &blob.sha256, 1000)
        .await
        .unwrap();
    let uri_hit = db
        .find_cas_blob_by_uri(uri)
        .await
        .unwrap()
        .expect("uri hit");
    assert_eq!(uri_hit.sha256, blob.sha256);

    let job_id = "job_pin_test";
    db.create_install_job(&InstallJobRow {
        id: job_id.to_string(),
        instance_id: Some(inst.id.clone()),
        job_kind: "install_modpack".to_string(),
        state: "running".to_string(),
        rollback_snapshot_id: None,
        payload_json: "{}".to_string(),
        updated_at: 1000,
    })
    .await
    .unwrap();
    db.pin_job_blob_ref(job_id, &blob.sha256).await.unwrap();

    let gc_pinned = gc_cas_blobs(&db, &paths, 0).await.unwrap();
    assert_eq!(gc_pinned.deleted_blobs, 0);
    assert!(blob_path_for_sha256(&paths.store_dir, &blob.sha256).is_file());

    db.complete_install_job(job_id, 2000).await.unwrap();
    let gc_released = gc_cas_blobs(&db, &paths, 0).await.unwrap();
    assert_eq!(gc_released.deleted_blobs, 1);

    db.replace_override_baselines(
        &inst.id,
        &[OverrideBaselineRow {
            instance_id: inst.id.clone(),
            relative_path: "config/create.toml".to_string(),
            pack_version_id: "1.0.0".to_string(),
            baseline_sha256: "deadbeef".to_string(),
            file_size: 42,
            updated_at: 2000,
        }],
    )
    .await
    .unwrap();
    let rows = db.list_override_baselines(&inst.id).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].relative_path, "config/create.toml");
}
