mod common;

use std::fs::{self, File};
use std::io::Write;

use core_storage::parsers::lenient_zip::decode_zip_name_bytes;
use core_storage::parsers::mod_metadata::parse_jar_manifest;
use core_storage::world_peeler::is_safe_archive_rel_path;
use core_storage::*;
use zip::write::SimpleFileOptions;

use common::{create_test_instance, setup_test_env, write_synthetic_fabric_mod_jar};

/// Mutations while game is running (`is_running = true`) NEVER touch locked files on disk;
/// instead they serialize into `pending_instance_mutations` and auto-apply on process exit.
#[tokio::test]
async fn running_instance_queues_mutations_and_applies_on_exit() {
    let (dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_run", "RunningInst").await;

    let mod_1 = dir.path().join("iris.jar");
    let mod_2 = dir.path().join("ferritecore.jar");
    write_synthetic_fabric_mod_jar(&mod_1, "iris", "1.7.0", 512);
    write_synthetic_fabric_mod_jar(&mod_2, "ferritecore", "6.0.1", 512);

    import_local_paths_to_instance(
        &db,
        &paths,
        &inst,
        &game_dir,
        vec![mod_1.display().to_string()],
        false,
        None,
    )
    .await
    .expect("import mod_1");
    assert!(game_dir.join("mods/iris.jar").is_file());

    let toggle_res = toggle_instance_file(
        &db,
        &paths,
        &inst.id,
        &game_dir,
        "mods/iris.jar",
        false,
        true,
    )
    .await
    .expect("queue toggle");
    assert!(toggle_res.queued_for_exit);
    assert!(!toggle_res.applied_immediately);

    let import_res = import_local_paths_to_instance(
        &db,
        &paths,
        &inst,
        &game_dir,
        vec![mod_2.display().to_string()],
        true,
        None,
    )
    .await
    .expect("queue import");
    assert_eq!(import_res.queued_count, 1);

    assert!(game_dir.join("mods/iris.jar").is_file());
    assert!(!game_dir.join("mods/iris.jar.disabled").exists());
    assert!(!game_dir.join("mods/ferritecore.jar").exists());

    let gc_res = gc_cas_blobs(&db, &paths, 0).await.expect("gc");
    assert_eq!(gc_res.deleted_blobs, 0);

    let applied = apply_pending_mutations(&db, &paths, &inst.id, &game_dir)
        .await
        .expect("apply pending");
    assert_eq!(applied, 2);

    assert!(!game_dir.join("mods/iris.jar").exists());
    assert!(game_dir.join("mods/iris.jar.disabled").is_file());
    assert!(game_dir.join("mods/ferritecore.jar").is_file());
    assert!(
        list_pending_mutation_dtos(&db, &inst.id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn decouple_hardlink_creates_independent_writable_copy_leaving_cas_readonly() {
    let (dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_dec", "DecoupleTest").await;

    let mod_p = dir.path().join("legacy_self_mod.jar");
    write_synthetic_fabric_mod_jar(&mod_p, "legacy_mod", "1.0", 256);
    import_local_paths_to_instance(
        &db,
        &paths,
        &inst,
        &game_dir,
        vec![mod_p.display().to_string()],
        false,
        None,
    )
    .await
    .expect("import");

    let row_before = db
        .get_instance_file(&inst.id, "mods/legacy_self_mod.jar")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row_before.link_mode, "hardlink");

    decouple_instance_file_to_copy(
        &db,
        &paths,
        &inst.id,
        &game_dir,
        "mods/legacy_self_mod.jar",
        false,
    )
    .await
    .expect("decouple");

    let row_after = db
        .get_instance_file(&inst.id, "mods/legacy_self_mod.jar")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row_after.link_mode, "copy");

    let disk_file = game_dir.join("mods/legacy_self_mod.jar");
    let blob_file = blob_path_for_sha256(&paths.store_dir, &row_after.blob_sha256);
    assert!(
        !fs::metadata(&disk_file).unwrap().permissions().readonly(),
        "decoupled copy must be writable"
    );
    assert!(
        fs::metadata(&blob_file).unwrap().permissions().readonly(),
        "underlying CAS blob must remain strictly read-only"
    );
    assert!(
        !stat_file_fingerprint(&disk_file)
            .unwrap()
            .same_physical_inode(stat_file_fingerprint(&blob_file).unwrap()),
        "decoupled copy must have a distinct physical inode"
    );
}

#[test]
fn cjk_filenames_never_panic_on_suffix_stripping_or_normalization() {
    assert_eq!(
        strip_disabled_suffix("配套材质包.zip"),
        ("配套材质包.zip", true)
    );
    assert_eq!(
        strip_disabled_suffix("配套材质包.zip.disabled"),
        ("配套材质包.zip", false)
    );
    assert_eq!(
        strip_disabled_suffix("中文模组.jar.DISABLED"),
        ("中文模组.jar", false)
    );
    assert_eq!(
        normalize_mod_filename("汉化模组.jar.zip", false),
        "汉化模组.jar"
    );
    assert_eq!(normalize_mod_filename("材质.apk", false), "材质.jar");
    assert!(analyze_nested_world_archive("中文测试", &["套娃中文/level.dat"]).is_some());
    assert!(analyze_nested_world_archive("中文测试", &["配套材质包.zip"]).is_none());
    assert!(!is_safe_archive_rel_path("CON .txt"));
    assert!(!is_safe_archive_rel_path("folder./level.dat"));
    assert_eq!(
        normalize_mod_filename("UPPERCASE.JAR", false),
        "UPPERCASE.jar"
    );
}

#[test]
fn mod_with_bundled_template_level_dat_is_classified_as_mod_not_world_save() {
    let dir = tempfile::tempdir().expect("tempdir");
    let jar = dir.path().join("skyblock_template_mod.jar");
    {
        let f = File::create(&jar).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("fabric.mod.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(
            br#"{"schemaVersion":1,"id":"skyblock_mod","name":"Skyblock Mod","version":"1.0.0"}"#,
        )
        .unwrap();
        w.start_file(
            "assets/skyblock/template/level.dat",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"TEMPLATE_LEVEL_DAT").unwrap();
        w.finish().unwrap();
    }

    let (kind, meta) = parse_archive_metadata(&jar, "skyblock_template_mod.jar").expect("parse");
    assert_eq!(kind, DetectedResourceKind::Mod);
    assert_eq!(meta.mod_id.as_deref(), Some("skyblock_mod"));
}

#[tokio::test]
async fn pending_mutations_coalesce_contradictory_actions_and_support_single_cancel() {
    let (dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_coal", "Coalesce").await;

    let mod_a = dir.path().join("alpha.jar");
    let mod_b = dir.path().join("beta.jar");
    write_synthetic_fabric_mod_jar(&mod_a, "alpha", "1.0", 256);
    write_synthetic_fabric_mod_jar(&mod_b, "beta", "1.0", 256);

    import_local_paths_to_instance(
        &db,
        &paths,
        &inst,
        &game_dir,
        vec![mod_a.display().to_string()],
        false,
        None,
    )
    .await
    .expect("import alpha");

    toggle_instance_file(
        &db,
        &paths,
        &inst.id,
        &game_dir,
        "mods/alpha.jar",
        false,
        true,
    )
    .await
    .expect("toggle off");
    assert_eq!(
        list_pending_mutation_dtos(&db, &inst.id)
            .await
            .unwrap()
            .len(),
        1
    );

    toggle_instance_file(
        &db,
        &paths,
        &inst.id,
        &game_dir,
        "mods/alpha.jar",
        true,
        true,
    )
    .await
    .expect("toggle back on");
    assert!(
        list_pending_mutation_dtos(&db, &inst.id)
            .await
            .unwrap()
            .is_empty(),
        "toggling back to disk state must cancel queued toggle"
    );

    import_local_paths_to_instance(
        &db,
        &paths,
        &inst,
        &game_dir,
        vec![mod_b.display().to_string()],
        true,
        None,
    )
    .await
    .expect("queue beta");
    let queued = list_pending_mutation_dtos(&db, &inst.id).await.unwrap();
    assert_eq!(queued.len(), 1);
    let q_id = queued[0].id.get() as i64;

    assert!(cancel_pending_mutation(&db, &inst.id, q_id).await.unwrap());
    assert!(
        list_pending_mutation_dtos(&db, &inst.id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn decoupled_writable_copy_stays_copy_even_after_self_modification() {
    let (dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_selfmod", "SelfMod").await;

    let mod_src = dir.path().join("legacy_mutator.jar");
    write_synthetic_fabric_mod_jar(&mod_src, "legacy_mutator", "1.0", 256);
    import_local_paths_to_instance(
        &db,
        &paths,
        &inst,
        &game_dir,
        vec![mod_src.display().to_string()],
        false,
        None,
    )
    .await
    .unwrap();

    decouple_instance_file_to_copy(
        &db,
        &paths,
        &inst.id,
        &game_dir,
        "mods/legacy_mutator.jar",
        false,
    )
    .await
    .unwrap();

    let disk_jar = game_dir.join("mods/legacy_mutator.jar");
    write_synthetic_fabric_mod_jar(&disk_jar, "legacy_mutator", "1.0-patched", 320);

    let _ = sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .unwrap();

    let row = db
        .get_instance_file(&inst.id, "mods/legacy_mutator.jar")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.link_mode, "copy",
        "self-modified decoupled copy MUST remain a writable Copy, not be forced back to readonly Hardlink!"
    );
    assert!(!fs::metadata(&disk_jar).unwrap().permissions().readonly());
}

#[test]
fn sniffer_detects_hmcl_and_single_folder_wrapped_modpacks_as_modpack_not_world_save() {
    let dir = tempfile::tempdir().expect("tempdir");

    let hmcl_zip = dir.path().join("hmcl_with_template_save.zip");
    {
        let f = File::create(&hmcl_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("modpack.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"name":"HMCL Pack","version":"1.0","gameVersion":"1.20.1"}"#)
            .unwrap();
        w.start_file(
            "minecraft/saves/Demo/level.dat",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"TEMPLATE_SAVE").unwrap();
        w.finish().unwrap();
    }
    let (kind_hmcl, _) = parse_archive_metadata(&hmcl_zip, "hmcl_with_template_save.zip").unwrap();
    assert!(
        matches!(kind_hmcl, DetectedResourceKind::Modpack { .. }),
        "expected HMCL pack to be detected as Modpack, got: {kind_hmcl:?}"
    );

    let mmc_zip = dir.path().join("wrapped_mmc.zip");
    {
        let f = File::create(&mmc_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("MyPack/mmc-pack.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"components":[{"uid":"net.minecraft","version":"1.20.1"}]}"#)
            .unwrap();
        w.finish().unwrap();
    }
    let (kind_mmc, _) = parse_archive_metadata(&mmc_zip, "wrapped_mmc.zip").unwrap();
    assert!(
        matches!(kind_mmc, DetectedResourceKind::Modpack { .. }),
        "expected wrapped MultiMC pack to be detected as Modpack, got: {kind_mmc:?}"
    );
}

#[test]
fn root_level_world_preserves_internal_datapacks_and_decodes_gb18030_trail_backslash() {
    let plan = analyze_nested_world_archive(
        "RootWorld",
        &[
            "level.dat",
            "datapacks/my_datapack.zip",
            "resources.zip",
            "region/r.0.0.mca",
        ],
    )
    .expect("root world plan");
    assert_eq!(plan.internal_world_root_prefix, "");
    assert!(
        plan.companion_resourcepack_entries.is_empty(),
        "internal datapacks/*.zip & resources.zip must NOT be stripped as outer companion packs!"
    );

    let (gbk_bytes, _, _) = encoding_rs::GB18030.encode("乗风世界/level.dat");
    assert!(
        gbk_bytes.contains(&b'\\'),
        "fixture must contain 0x5C trail byte"
    );
    let decoded = decode_zip_name_bytes(&gbk_bytes);
    assert_eq!(decoded, "乗风世界/level.dat");

    assert!(!is_safe_archive_rel_path("mods/a.jar:stream"));
    assert!(!is_safe_archive_rel_path("COM\u{00B9}/level.dat"));
    assert!(!is_safe_archive_rel_path("."));
}

#[test]
fn parses_72byte_wrapped_manifest_and_mods_toml_placeholder() {
    let mf = "Manifest-Version: 1.0\r\nImplementation-Version: 2.3.4-beta\r\n +build.99\r\nMixinConfigs: demo.mixins.json, extra.mixins.json\r\n";
    let map = parse_jar_manifest(mf);
    assert_eq!(
        map.get("implementation-version").map(String::as_str),
        Some("2.3.4-beta+build.99")
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let jar = dir.path().join("create-demo.jar.zip");
    {
        let f = File::create(&jar).expect("create");
        let mut w = zip::ZipWriter::new(f);
        w.start_file("META-INF/MANIFEST.MF", SimpleFileOptions::default())
            .unwrap();
        w.write_all(mf.as_bytes()).unwrap();
        w.start_file("META-INF/neoforge.mods.toml", SimpleFileOptions::default())
            .unwrap();
        w.write_all(
            br#"
modLoader="javafml"
[[mods]]
modId="create_demo"
version="${file.jarVersion}"
displayName="Create Demo"
[[mixins]]
config="create_demo.mixins.json"
"#,
        )
        .unwrap();
        w.finish().unwrap();
    }

    let (kind, meta) = parse_archive_metadata(&jar, "create-demo.jar.zip").expect("parse");
    assert_eq!(kind, DetectedResourceKind::Mod);
    assert_eq!(meta.mod_id.as_deref(), Some("create_demo"));
    assert_eq!(meta.mod_name.as_deref(), Some("Create Demo"));
    assert_eq!(meta.mod_version.as_deref(), Some("2.3.4-beta+build.99"));
    assert!(meta.loader_flags.contains(&"neoforge".to_string()));
    assert!(
        meta.mixin_configs
            .contains(&"create_demo.mixins.json".to_string())
    );
    assert!(meta.mixin_configs.contains(&"demo.mixins.json".to_string()));
}
