// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, SystemTime};

use core_db::{CasBlobRow, Database, InstanceFileRow, InstanceRow};
use core_launcher::{
    CrashAnalyzerEngine, CrashDomain, DualZoneProcessBuffer, FixAction, collect_forensic_bundle,
    crash_analyzer::fixer::arg_references_dir_on_component_boundary, decode_hybrid_utf8_gb18030,
    is_fresh_from_current_run, is_zero_or_null_corrupted_file, read_log_bounded_safe,
    reset_corrupted_configs_safely, restore_world_level_dat_from_old, validate_single_mod_rel_path,
};
use zip::write::SimpleFileOptions;

fn make_test_instance(id: &str, name: &str, mc_version: &str, loader: &str) -> InstanceRow {
    InstanceRow {
        id: id.to_string(),
        name: name.to_string(),
        mc_version: mc_version.to_string(),
        primary_loader: loader.to_string(),
        primary_loader_version: Some("0.16.9".to_string()),
        install_stage: "ready".to_string(),
        custom_game_dir: None,
        icon_path: None,
        java_override_path: None,
        jvm_memory_mode: "auto".to_string(),
        jvm_max_mb: Some(4096),
        jvm_gc_preset: "auto".to_string(),
        extra_jvm_args: None,
        gpu_preference: "high_performance".to_string(),
        bound_account_id: None,
        ime_guard_policy: "auto".to_string(),
        pre_load_hook: None,
        pre_launch_hook: None,
        wrapper_command: None,
        post_exit_hook: None,
        post_exit_policy: "always".to_string(),
        registered_shortcuts_json: None,
        modpack_meta_json: None,
        peer_sync_fingerprint: None,
        last_exit_abnormal: false,
        last_played_at: None,
        total_playtime_sec: 0,
        created_at: 1_700_000_000_000,
    }
}

async fn setup_test_db(root: &Path) -> Database {
    let db_path = root.join("db.sqlite");
    let backups = root.join("backups");
    fs::create_dir_all(&backups).unwrap();
    Database::connect_and_migrate(&db_path, &backups)
        .await
        .expect("connect sqlite")
}

#[tokio::test]
async fn diagnose_missing_forge_and_chinese_fabric_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let db = setup_test_db(dir.path()).await;
    let game_dir = dir.path().join("game");
    fs::create_dir_all(game_dir.join("mods")).unwrap();

    let inst_forge = make_test_instance("inst-forge", "ForgePack", "1.20.1", "forge");
    db.create_instance_with_components(&inst_forge, &[])
        .await
        .unwrap();
    let mut buf = DualZoneProcessBuffer::new();
    buf.push_line("[main/ERROR] [net.minecraftforge.fml.loading.ModSorter]: Missing or unsupported mandatory dependencies:".to_string());
    buf.push_line("Mod ID: 'geckolib', Requested by: 'alexscaves', Expected range: '[4.4,)', Actual version: '[MISSING]'".to_string());
    let bundle = collect_forensic_bundle(&game_dir, 1, 1001, None, Some(&buf));
    let report =
        CrashAnalyzerEngine::diagnose(&db, &inst_forge, &game_dir, None, Some(4096), &bundle).await;
    assert!(!report.issues.is_empty());
    let primary = &report.issues[0];
    assert_eq!(primary.domain, CrashDomain::ModDependency);
    match &primary.primary_fix {
        Some(FixAction::InstallMissingDependencies { requirements, .. }) => {
            assert!(
                requirements
                    .iter()
                    .any(|r| r.mod_id.eq_ignore_ascii_case("geckolib"))
            );
        }
        other => panic!("Expected InstallMissingDependencies, got {other:?}"),
    }

    let inst_fabric = make_test_instance("inst-fabric", "FabricPack", "1.21.1", "fabric");
    db.create_instance_with_components(&inst_fabric, &[])
        .await
        .unwrap();
    let mut buf_fab = DualZoneProcessBuffer::new();
    for line in [
        "Incompatible mod set!",
        "net.fabricmc.loader.impl.FormattedException: Some of your mods are incompatible with the game or each other!",
        "A potential solution has been determined, this may resolve your problem:",
        "	 - 安装 fabric-api，版本为 0.100.0 或更高版本。",
        "More details:",
        "	 - 模组 'Sodium' (sodium) 0.6.0 需要 fabric-api 的任何版本 (0.100.0+)，但缺失。",
    ] {
        buf_fab.push_line(line.to_string());
    }
    let bundle_fab = collect_forensic_bundle(&game_dir, 1, 1002, None, Some(&buf_fab));
    let report_fab =
        CrashAnalyzerEngine::diagnose(&db, &inst_fabric, &game_dir, None, Some(4096), &bundle_fab)
            .await;
    assert!(!report_fab.issues.is_empty());
    match &report_fab.issues[0].primary_fix {
        Some(FixAction::InstallMissingDependencies { requirements, .. }) => {
            assert!(
                requirements
                    .iter()
                    .any(|r| r.mod_id.to_ascii_lowercase().contains("fabric-api"))
            );
        }
        other => panic!("Expected Fabric InstallMissingDependencies, got {other:?}"),
    }
}

#[tokio::test]
async fn diagnose_unsupported_class_version_and_java9_legacy_forge() {
    let dir = tempfile::tempdir().unwrap();
    let db = setup_test_db(dir.path()).await;
    let game_dir = dir.path().join("game");
    fs::create_dir_all(&game_dir).unwrap();

    let inst21 = make_test_instance("inst-21", "MC 1.21.1", "1.21.1", "fabric");
    db.create_instance_with_components(&inst21, &[])
        .await
        .unwrap();
    let mut buf = DualZoneProcessBuffer::new();
    buf.push_line("java.lang.UnsupportedClassVersionError: net/minecraft/client/main/Main has been compiled by a more recent version of the Java Runtime (class file version 65.0), this version of the Java Runtime only recognizes class file versions up to 61.0".to_string());
    let bundle = collect_forensic_bundle(&game_dir, 1, 2001, None, Some(&buf));
    let report =
        CrashAnalyzerEngine::diagnose(&db, &inst21, &game_dir, None, Some(4096), &bundle).await;
    assert_eq!(report.issues[0].domain, CrashDomain::JavaRuntime);
    match &report.issues[0].primary_fix {
        Some(FixAction::SwitchManagedJava { target_major, .. }) => {
            assert_eq!(*target_major, 21);
        }
        other => panic!("Expected SwitchManagedJava(21), got {other:?}"),
    }

    let inst12 = make_test_instance("inst-12", "MC 1.12.2", "1.12.2", "forge");
    db.create_instance_with_components(&inst12, &[])
        .await
        .unwrap();
    let mut buf_legacy = DualZoneProcessBuffer::new();
    buf_legacy.push_line("java.lang.ClassCastException: class jdk.internal.loader.ClassLoaders$AppClassLoader cannot be cast to class java.net.URLClassLoader".to_string());
    let bundle_leg = collect_forensic_bundle(&game_dir, 1, 2002, None, Some(&buf_legacy));
    let report_leg =
        CrashAnalyzerEngine::diagnose(&db, &inst12, &game_dir, None, Some(4096), &bundle_leg).await;
    match &report_leg.issues[0].primary_fix {
        Some(FixAction::SwitchManagedJava { target_major, .. }) => {
            assert_eq!(*target_major, 8);
        }
        other => panic!("Expected SwitchManagedJava(8), got {other:?}"),
    }
}

#[tokio::test]
async fn pagefile_exhaustion_suppresses_heap_oom_and_decodes_gbk() {
    let dir = tempfile::tempdir().unwrap();
    let db = setup_test_db(dir.path()).await;
    let game_dir = dir.path().join("game");
    fs::create_dir_all(&game_dir).unwrap();
    let inst = make_test_instance("inst-pf", "HeavyPack", "1.20.1", "forge");
    db.create_instance_with_components(&inst, &[])
        .await
        .unwrap();

    let gbk_msg = "页面文件太小，无法完成操作。 (errno=1455)";
    let (gbk_bytes, _, _) = encoding_rs::GB18030.encode(gbk_msg);
    let decoded = decode_hybrid_utf8_gb18030(&gbk_bytes);
    assert!(decoded.contains("页面文件太小"));

    let mut buf = DualZoneProcessBuffer::new();
    buf.push_line("java.lang.OutOfMemoryError: Java heap space".to_string());
    buf.push_line(format!(
        "Native memory allocation (mmap) failed to map 1073741824 bytes for Failed to commit memory. {decoded}"
    ));
    let bundle = collect_forensic_bundle(&game_dir, 1, 3001, None, Some(&buf));
    let report =
        CrashAnalyzerEngine::diagnose(&db, &inst, &game_dir, None, Some(8192), &bundle).await;

    assert!(
        report
            .issues
            .iter()
            .any(|i| i.rule_id == "D2_WINDOWS_PAGEFILE_NATIVE_COMMIT_OOM")
    );
    assert!(
        !report
            .issues
            .iter()
            .any(|i| i.rule_id == "D1_JAVA_HEAP_SPACE_OOM")
    );
    assert!(
        !report
            .issues
            .iter()
            .any(|i| matches!(i.primary_fix, Some(FixAction::IncreaseJvmHeapMemory { .. })))
    );
}

#[tokio::test]
async fn mixin_culprit_locator_hits_sqlite_and_zip_fallback_and_non_ascii_jpms() {
    let dir = tempfile::tempdir().unwrap();
    let db = setup_test_db(dir.path()).await;
    let game_dir = dir.path().join("game");
    let mods_dir = game_dir.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();

    let inst = make_test_instance("inst-mix", "MixinTest", "1.20.1", "fabric");
    db.create_instance_with_components(&inst, &[])
        .await
        .unwrap();

    db.upsert_cas_blob(&CasBlobRow {
        sha256: "a".repeat(64),
        sha1: "b".repeat(40),
        murmur2_fingerprint: None,
        file_size: 1234,
        resource_type: "mod".to_string(),
        mod_id: Some("culpritmod".to_string()),
        mod_name: Some("Culprit Mod".to_string()),
        mod_version: Some("1.0.0".to_string()),
        loader_flags: Some("fabric".to_string()),
        provided_mod_ids_json: Some(r#"["culpritmod"]"#.to_string()),
        mixin_configs_json: Some(r#"["culprit.mixins.json"]"#.to_string()),
        max_class_major: Some(61),
        icon_sha1: None,
        upstream_source: None,
        upstream_project_id: None,
        upstream_file_id: None,
        created_at: 1_700_000_000_000,
    })
    .await
    .unwrap();
    db.upsert_instance_file(&InstanceFileRow {
        instance_id: inst.id.clone(),
        relative_path: "mods/culprit-1.0.0.jar".to_string(),
        blob_sha256: "a".repeat(64),
        enabled: true,
        link_mode: "hardlink".to_string(),
        origin: "user_added".to_string(),
        version_locked: false,
        updated_at: 1_700_000_000_000,
    })
    .await
    .unwrap();

    let loose_jar = mods_dir.join("loose-mixin-2.0.jar");
    {
        let f = File::create(&loose_jar).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        zw.start_file("loose.mixins.json", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(br#"{"package":"com.example.loose.mixin"}"#)
            .unwrap();
        zw.finish().unwrap();
    }

    let mut buf1 = DualZoneProcessBuffer::new();
    buf1.push_line("org.spongepowered.asm.mixin.transformer.throwables.MixinTransformerError: An unexpected critical error was encountered".to_string());
    buf1.push_line("Caused by: org.spongepowered.asm.mixin.injection.throwables.InvalidInjectionException: Critical injection failure from culprit.mixins.json:TickMixin".to_string());
    let b1 = collect_forensic_bundle(&game_dir, 1, 4001, None, Some(&buf1));
    let r1 = CrashAnalyzerEngine::diagnose(&db, &inst, &game_dir, None, Some(4096), &b1).await;
    match &r1.issues[0].primary_fix {
        Some(FixAction::DisableSuspectMods { targets, .. }) => {
            assert!(
                targets
                    .iter()
                    .any(|t| t.relative_path == "mods/culprit-1.0.0.jar")
            );
        }
        other => panic!("Expected DisableSuspectMods for SQLite mixin hit, got {other:?}"),
    }

    let mut buf1b = DualZoneProcessBuffer::new();
    buf1b.push_line("java.lang.RuntimeException: Error parsing or using Mixin config culprit.mixins.json for mod culpritmod".to_string());
    buf1b.push_line("Caused by: org.spongepowered.asm.launch.MixinInitialisationError: Error initialising mixin config culprit.mixins.json".to_string());
    let b1b = collect_forensic_bundle(&game_dir, 1, 4004, None, Some(&buf1b));
    let r1b = CrashAnalyzerEngine::diagnose(&db, &inst, &game_dir, None, Some(4096), &b1b).await;
    match &r1b.issues[0].primary_fix {
        Some(FixAction::DisableSuspectMods { targets, .. }) => {
            assert!(
                targets
                    .iter()
                    .any(|t| t.relative_path == "mods/culprit-1.0.0.jar")
            );
        }
        other => panic!("Expected DisableSuspectMods for FabricMixinBootstrap, got {other:?}"),
    }

    let mut buf2 = DualZoneProcessBuffer::new();
    buf2.push_line("org.spongepowered.asm.mixin.injection.throwables.InjectionError: Critical injection failure from loose.mixins.json:RenderMixin".to_string());
    let b2 = collect_forensic_bundle(&game_dir, 1, 4002, None, Some(&buf2));
    let r2 = CrashAnalyzerEngine::diagnose(&db, &inst, &game_dir, None, Some(4096), &b2).await;
    match &r2.issues[0].primary_fix {
        Some(FixAction::DisableSuspectMods { targets, .. }) => {
            assert!(
                targets
                    .iter()
                    .any(|t| t.relative_path == "mods/loose-mixin-2.0.jar")
            );
        }
        other => panic!("Expected DisableSuspectMods for ZIP fallback hit, got {other:?}"),
    }

    fs::write(mods_dir.join("拔刀剑.jar"), b"PK\x03\x04").unwrap();
    let mut buf3 = DualZoneProcessBuffer::new();
    buf3.push_line(
        "java.lang.module.FindException: Unable to derive module descriptor for mods/拔刀剑.jar"
            .to_string(),
    );
    buf3.push_line("Caused by: java.lang.IllegalArgumentException: Invalid module name: '' is not a Java identifier".to_string());
    let b3 = collect_forensic_bundle(&game_dir, 1, 4003, None, Some(&buf3));
    let r3 = CrashAnalyzerEngine::diagnose(&db, &inst, &game_dir, None, Some(4096), &b3).await;
    match &r3.issues[0].primary_fix {
        Some(FixAction::NormalizeNonAsciiModFilenames { rename_pairs, .. }) => {
            assert!(rename_pairs.iter().any(|p| {
                p.old_rel_path == "mods/拔刀剑.jar"
                    && p.new_rel_path.starts_with("mods/mcmod_")
                    && p.new_rel_path.is_ascii()
            }));
        }
        other => panic!("Expected NormalizeNonAsciiModFilenames, got {other:?}"),
    }
}

#[tokio::test]
async fn diagnose_exclamation_in_windows_username_matches_before_redaction_and_redacts_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let db = setup_test_db(dir.path()).await;
    let game_dir = dir.path().join("game");
    fs::create_dir_all(&game_dir).unwrap();

    let inst = make_test_instance("inst-bang", "BangPath", "1.20.1", "forge");
    db.create_instance_with_components(&inst, &[])
        .await
        .unwrap();

    // `!` is inside the Windows username (`C:\Users\BangUser!\...`).
    // Pre-redacting corpus to `C:\Users\<USER>\...` would erase `!` and miss `G2_EXCLAMATION_OR_EQUALS_IN_PATH_BUG`!
    let mut buf = DualZoneProcessBuffer::new();
    buf.push_line(
        r"java.nio.file.InvalidPathException: Illegal char <!> in jar:file:/C:/Users/BangUser!/AppData/Roaming/.minecraft/mods/demo.jar!/META-INF/mods.toml"
            .to_string(),
    );
    let bundle = collect_forensic_bundle(&game_dir, 1, 9901, None, Some(&buf));
    let report =
        CrashAnalyzerEngine::diagnose(&db, &inst, &game_dir, None, Some(4096), &bundle).await;

    let g2 = report
        .issues
        .iter()
        .find(|i| i.rule_id == "G2_EXCLAMATION_OR_EQUALS_IN_PATH_BUG")
        .expect("G2 rule MUST detect `!` inside Windows username before redaction!");
    assert!(
        !g2.evidence_snippet.contains("BangUser!"),
        "outgoing evidence_snippet MUST still be redacted: {}",
        g2.evidence_snippet
    );
}

#[tokio::test]
async fn diagnose_duplicate_mods_suggests_disabling_duplicate_jar() {
    let dir = tempfile::tempdir().unwrap();
    let db = setup_test_db(dir.path()).await;
    let game_dir = dir.path().join("game");
    let mods_dir = game_dir.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();
    fs::write(mods_dir.join("sodium-0.5.8.jar"), b"PK\x03\x04").unwrap();
    fs::write(mods_dir.join("sodium-0.5.11.jar"), b"PK\x03\x04").unwrap();

    let inst = make_test_instance("inst-dup", "DupPack", "1.20.1", "forge");
    db.create_instance_with_components(&inst, &[])
        .await
        .unwrap();

    let mut buf = DualZoneProcessBuffer::new();
    buf.push_line(
        "net.minecraftforge.fml.loading.EarlyLoadingException: Found duplicate mods:".to_string(),
    );
    buf.push_line(
        "Found a duplicate mod sodium at [mods/sodium-0.5.8.jar, mods/sodium-0.5.11.jar]"
            .to_string(),
    );
    let bundle = collect_forensic_bundle(&game_dir, 1, 6001, None, Some(&buf));
    let report =
        CrashAnalyzerEngine::diagnose(&db, &inst, &game_dir, None, Some(4096), &bundle).await;
    assert!(!report.issues.is_empty());
    assert_eq!(report.issues[0].rule_id, "B3_DUPLICATE_MODS_INSTALLED");
    match &report.issues[0].primary_fix {
        Some(FixAction::DisableSuspectMods { targets, .. }) => {
            assert_eq!(targets.len(), 1);
            assert_eq!(targets[0].relative_path, "mods/sodium-0.5.8.jar");
        }
        other => panic!("Expected DisableSuspectMods, got {other:?}"),
    }
}

#[test]
fn corrupted_serverconfig_backup_and_level_dat_old_gzip_restore() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join(".minecraft");
    let srv_cfg = game_dir.join("saves/MyWorld/serverconfig/create-server.toml");
    fs::create_dir_all(srv_cfg.parent().unwrap()).unwrap();
    fs::write(&srv_cfg, vec![0u8; 64]).unwrap();
    assert!(is_zero_or_null_corrupted_file(&srv_cfg));

    let level_dat = game_dir.join("saves/MyWorld/level.dat");
    fs::write(&level_dat, b"CORRUPTED_NON_GZIP").unwrap();

    let reset_details = reset_corrupted_configs_safely(&game_dir, &[], true, true).unwrap();
    assert!(!srv_cfg.exists());
    assert!(
        reset_details
            .iter()
            .any(|d| d.to_string_lossy().contains("create-server.toml"))
    );
    assert!(level_dat.exists());

    let level_old = game_dir.join("saves/MyWorld/level.dat_old");
    fs::write(&level_old, b"NOT_GZIP").unwrap();
    assert!(restore_world_level_dat_from_old(&game_dir, "MyWorld").is_err());

    fs::write(&level_old, [0x1F, 0x8B, 0x08, 0x00, 0xAA, 0xBB]).unwrap();
    assert!(restore_world_level_dat_from_old(&game_dir, "MyWorld").is_err());

    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"VALID_NBT_WORLD_PAYLOAD").unwrap();
    let valid_gz = encoder.finish().unwrap();
    fs::write(&level_old, &valid_gz).unwrap();
    let restored_msg = restore_world_level_dat_from_old(&game_dir, "MyWorld").unwrap();
    assert!(restored_msg.contains("level.dat_old"));
    assert_eq!(fs::read(&level_dat).unwrap(), valid_gz);
}

#[test]
fn anti_stale_crash_report_firewall_bounded_reader_and_zombie_path_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join(".minecraft");
    let cr_dir = game_dir.join("crash-reports");
    fs::create_dir_all(&cr_dir).unwrap();

    let now = SystemTime::now();
    let future_start = now + Duration::from_secs(10);
    let old_file = cr_dir.join("crash-2023-01-01-client.txt");
    fs::write(&old_file, "Old crash report: java.lang.OutOfMemoryError").unwrap();
    assert!(!is_fresh_from_current_run(&old_file, future_start));
    let bundle_stale = collect_forensic_bundle(&game_dir, 1, 5001, Some(future_start), None);
    assert!(bundle_stale.crash_report_text.is_none());
    fs::remove_file(&old_file).unwrap();

    let big_log = game_dir.join("huge.log");
    {
        let mut f = File::create(&big_log).unwrap();
        writeln!(f, "BOOT_HEAD_SIGNATURE_LINE_0001").unwrap();
        let filler = "x".repeat(1020) + "\n";
        for _ in 0..(10 * 1024) {
            f.write_all(filler.as_bytes()).unwrap();
        }
        writeln!(f, "DEATH_TAIL_SIGNATURE_LINE_9999").unwrap();
    }
    let bounded = read_log_bounded_safe(&big_log).unwrap();
    assert!(bounded.contains("BOOT_HEAD_SIGNATURE_LINE_0001"));
    assert!(bounded.contains("DEATH_TAIL_SIGNATURE_LINE_9999"));
    assert!(bounded.contains("MorphCraft Truncated Middle Log Loop"));
    assert!(bounded.len() < 3 * 1024 * 1024);

    // Fixer mod path fence + forged stdout path firewall
    let outside_secret = dir.path().join("secret_db.sqlite");
    fs::write(&outside_secret, b"TOP_SECRET_SQLITE_DATA").unwrap();
    fs::create_dir_all(game_dir.join("mods")).unwrap();
    assert!(validate_single_mod_rel_path(&game_dir, "../secret_db.sqlite").is_err());
    assert!(validate_single_mod_rel_path(&game_dir, "mods/../secret.jar").is_err());
    assert!(validate_single_mod_rel_path(&game_dir, "mods/subdir/mod.jar").is_err());
    assert!(validate_single_mod_rel_path(&game_dir, "config/foo.toml").is_err());
    assert!(validate_single_mod_rel_path(&game_dir, "mods/not_a_mod.txt").is_err());
    assert!(validate_single_mod_rel_path(&game_dir, "mods/valid-mod.jar").is_ok());

    let mut buf = DualZoneProcessBuffer::new();
    buf.push_line(format!(
        "#@!@# Game crashed! Crash report saved to: #@!@# {}",
        outside_secret.display()
    ));
    buf.push_line("# An error report file with more information is saved as:".to_string());
    buf.push_line(format!("# {}", outside_secret.display()));
    let bundle = collect_forensic_bundle(&game_dir, 1, 7001, Some(SystemTime::now()), Some(&buf));
    assert!(bundle.crash_report_text.is_none());
    assert!(bundle.hs_err_text.is_none());

    // Exact path-component boundary check for zombie javaw termination (`pack1` vs `pack10`)
    let target_pack1 = Path::new(r"D:\Instances\pack1\.minecraft");
    assert!(arg_references_dir_on_component_boundary(
        r"D:\Instances\pack1\.minecraft",
        target_pack1
    ));
    assert!(arg_references_dir_on_component_boundary(
        r"-Djava.library.path=D:\Instances\pack1\.minecraft\natives",
        target_pack1
    ));
    assert!(
        !arg_references_dir_on_component_boundary(r"D:\Instances\pack10\.minecraft", target_pack1),
        "pack10 MUST NEVER match pack1!"
    );
}
