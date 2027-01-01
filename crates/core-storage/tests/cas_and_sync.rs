mod common;

use std::fs::{self, File};
use std::io::Write;

use core_db::Database;
use core_storage::*;
use zip::write::SimpleFileOptions;

use common::{create_test_instance, setup_test_env, write_synthetic_fabric_mod_jar};

/// 5 isolated instances × 100 identical Mods -> store/blobs holds strictly 1 physical read-only
/// copy (~80% saved bytes), and unlinking 20 hardlinked Mods in Instance 1 leaves the CAS blob
/// AND Instances 2..5 strictly `readonly() == true` and byte-intact!
#[tokio::test]
async fn cas_five_instances_100_mods_dedup_and_readonly_unlink() {
    let (dir, db, paths) = setup_test_env().await;

    let src_dir = dir.path().join("mod_sources");
    fs::create_dir_all(&src_dir).unwrap();
    let mut mod_paths = Vec::with_capacity(100);
    for i in 0..100u32 {
        let p = src_dir.join(format!("synthetic_mod_{i:03}.jar"));
        write_synthetic_fabric_mod_jar(&p, &format!("mod_{i:03}"), "1.0.0", 2048);
        mod_paths.push(p.display().to_string());
    }

    let mut instances = Vec::new();
    for idx in 1..=5u32 {
        let (inst, gdir) = create_test_instance(
            &db,
            &paths,
            &format!("inst_{idx}"),
            &format!("Instance {idx}"),
        )
        .await;
        let report = import_local_paths_to_instance(
            &db,
            &paths,
            &inst,
            &gdir,
            mod_paths.clone(),
            false,
            None,
        )
        .await
        .expect("import 100 mods");
        assert_eq!(report.installed_count, 100);
        assert_eq!(report.error_count, 0);
        instances.push((inst, gdir));
    }

    let stats = get_cas_storage_stats(&db).await.expect("stats");
    assert_eq!(stats.unique_blobs, 100);
    assert_eq!(stats.instance_links_count, 500);
    assert_eq!(stats.hardlinked_files_count, 500);
    assert_eq!(stats.copied_files_count, 0);
    assert_eq!(
        stats.logical_instance_bytes.get(),
        stats.physical_bytes.get() * 5
    );
    assert_eq!(stats.saved_bytes.get(), stats.physical_bytes.get() * 4);

    let inst1_files = db.list_instance_files("inst_1").await.expect("list");
    assert_eq!(inst1_files.len(), 100);
    for f in &inst1_files {
        let bp = blob_path_for_sha256(&paths.store_dir, &f.blob_sha256);
        assert!(
            fs::metadata(&bp).unwrap().permissions().readonly(),
            "CAS blob {} must be read-only",
            bp.display()
        );
    }

    let removed_targets: Vec<(String, String)> = inst1_files
        .iter()
        .take(20)
        .map(|f| (f.relative_path.clone(), f.blob_sha256.clone()))
        .collect();
    for (rel, _) in &removed_targets {
        let res = remove_instance_file(&db, &paths, "inst_1", &instances[0].1, rel, false)
            .await
            .expect("remove mod");
        assert!(res.applied_immediately);
    }

    for (rel, sha) in &removed_targets {
        let bp = blob_path_for_sha256(&paths.store_dir, sha);
        assert!(
            fs::metadata(&bp).unwrap().permissions().readonly(),
            "CAS blob {} LOST read-only protection after unlinking inst_1!",
            bp.display()
        );
        for (_, gdir) in &instances[1..] {
            let peer_file = gdir.join(rel);
            assert!(peer_file.is_file());
            assert!(
                fs::metadata(&peer_file).unwrap().permissions().readonly(),
                "Peer instance hardlink {} lost read-only bit!",
                peer_file.display()
            );
        }
    }
}

#[tokio::test]
async fn malformed_extensions_modpack_interception_and_fast_inode_cache() {
    let (dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_ext", "ExtTest").await;

    let qq_mod = dir.path().join("jei-1.20.1.jar.zip");
    let apk_mod = dir.path().join("jade-1.20.1.apk");
    write_synthetic_fabric_mod_jar(&qq_mod, "jei", "15.2.0", 256);
    write_synthetic_fabric_mod_jar(&apk_mod, "jade", "11.6.0", 256);

    let mrpack = dir.path().join("SomeModpack.mrpack");
    {
        let f = File::create(&mrpack).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"formatVersion":1,"game":"minecraft","name":"My Great Pack"}"#)
            .unwrap();
        w.finish().unwrap();
    }

    let report = import_local_paths_to_instance(
        &db,
        &paths,
        &inst,
        &game_dir,
        vec![
            qq_mod.display().to_string(),
            apk_mod.display().to_string(),
            mrpack.display().to_string(),
        ],
        false,
        None,
    )
    .await
    .expect("import");

    assert_eq!(report.installed_count, 2);
    assert_eq!(report.warning_count, 1);
    assert!(game_dir.join("mods/jei-1.20.1.jar").is_file());
    assert!(game_dir.join("mods/jade-1.20.1.jar").is_file());
    assert!(!game_dir.join("mods/SomeModpack.mrpack").exists());

    fs::write(
        game_dir.join("mods/corrupt_half_download.jar"),
        b"NOT_A_ZIP",
    )
    .unwrap();
    let sync1 = sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .expect("sync1");
    assert_eq!(sync1.cache_hits, 2);
    assert_eq!(sync1.skipped_errors, 1);

    let sync2 = sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .expect("sync2");
    assert_eq!(sync2.cache_hits, 2);
    assert_eq!(sync2.newly_ingested, 0);
    assert_eq!(sync2.skipped_errors, 1);
}

#[tokio::test]
async fn remove_dir_all_preserving_cas_readonly_cleans_instance_without_unsealing_cas_blobs() {
    let (dir, db, paths) = setup_test_env().await;
    let (inst_a, gdir_a) = create_test_instance(&db, &paths, "inst_del_a", "DelA").await;
    let (inst_b, gdir_b) = create_test_instance(&db, &paths, "inst_del_b", "DelB").await;

    let mod_src = dir.path().join("shared_sodium.jar");
    write_synthetic_fabric_mod_jar(&mod_src, "sodium", "0.5.8", 512);
    for (inst, gdir) in [(&inst_a, &gdir_a), (&inst_b, &gdir_b)] {
        import_local_paths_to_instance(
            &db,
            &paths,
            inst,
            gdir,
            vec![mod_src.display().to_string()],
            false,
            None,
        )
        .await
        .expect("import");
    }

    let sha = db
        .get_instance_file(&inst_a.id, "mods/shared_sodium.jar")
        .await
        .unwrap()
        .unwrap()
        .blob_sha256;
    let blob_path = blob_path_for_sha256(&paths.store_dir, &sha);

    let inst_a_root = paths.instances_dir.join(&inst_a.id);
    remove_dir_all_preserving_cas_readonly(&inst_a_root)
        .expect("remove_dir_all_preserving_cas_readonly must succeed on read-only hardlinks");
    assert!(!inst_a_root.exists());

    assert!(fs::metadata(&blob_path).unwrap().permissions().readonly());
    let peer_mod = gdir_b.join("mods/shared_sodium.jar");
    assert!(peer_mod.is_file());
    assert!(fs::metadata(&peer_mod).unwrap().permissions().readonly());
}

#[tokio::test]
async fn recover_interrupted_jobs_clears_stale_install_job_blob_refs_so_gc_reclaims() {
    let (dir, db, paths) = setup_test_env().await;
    let sample = dir.path().join("orphan_mod.jar");
    write_synthetic_fabric_mod_jar(&sample, "orphan", "1.0", 256);

    let job_id = "crashed_job_001";
    db.create_install_job(&core_db::InstallJobRow {
        id: job_id.to_string(),
        instance_id: None,
        job_kind: "install_modpack".to_string(),
        state: "running".to_string(),
        rollback_snapshot_id: None,
        payload_json: "{}".to_string(),
        updated_at: 1000,
    })
    .await
    .unwrap();

    let (blob, _) = ingest_file_into_cas_with_provenance_and_pin(
        &db,
        &paths,
        &sample,
        ParsedBlobMetadata::default(),
        "modrinth",
        Some("proj1"),
        Some("ver1"),
        Some(job_id),
    )
    .await
    .unwrap();

    assert!(db.has_running_install_jobs().await.unwrap());
    assert_eq!(gc_cas_blobs(&db, &paths, 0).await.unwrap().deleted_blobs, 0);

    db.close().await;
    let db_reopened = Database::connect_and_migrate(&paths.db_file, &paths.backups_dir)
        .await
        .unwrap();
    assert!(!db_reopened.has_running_install_jobs().await.unwrap());

    let gc = gc_cas_blobs(&db_reopened, &paths, 0).await.unwrap();
    assert_eq!(gc.deleted_blobs, 1);
    assert!(!blob_path_for_sha256(&paths.store_dir, &blob.sha256).exists());
}

#[tokio::test]
async fn upsert_cas_blob_preserves_authoritative_modrinth_provenance_across_local_sync() {
    let (dir, db, paths) = setup_test_env().await;
    let sample = dir.path().join("sodium.jar");
    write_synthetic_fabric_mod_jar(&sample, "sodium", "0.5.8", 256);

    let (blob, _) = ingest_file_into_cas_with_provenance(
        &db,
        &paths,
        &sample,
        ParsedBlobMetadata {
            resource_type: "mod".to_string(),
            mod_id: Some("sodium".to_string()),
            ..Default::default()
        },
        "modrinth",
        Some("AANobbMI"),
        Some("ver_58"),
    )
    .await
    .unwrap();

    let _ = ingest_file_into_cas(
        &db,
        &paths,
        &sample,
        ParsedBlobMetadata {
            resource_type: "mod".to_string(),
            mod_id: Some("sodium".to_string()),
            ..Default::default()
        },
        "local_sync",
    )
    .await
    .unwrap();

    let persisted = db.get_cas_blob(&blob.sha256).await.unwrap().unwrap();
    assert_eq!(persisted.upstream_source.as_deref(), Some("modrinth"));
    assert_eq!(persisted.upstream_project_id.as_deref(), Some("AANobbMI"));
    assert_eq!(persisted.upstream_file_id.as_deref(), Some("ver_58"));
}

#[tokio::test]
async fn sync_instance_content_uses_physical_inode_fast_path_preserving_modpack_origin_without_fs_cache()
 {
    let (dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_ino", "InodeFast").await;

    let sample = dir.path().join("pack_mod.jar");
    write_synthetic_fabric_mod_jar(&sample, "pack_mod", "1.0", 512);
    let (blob, _) = ingest_file_into_cas_with_provenance(
        &db,
        &paths,
        &sample,
        ParsedBlobMetadata {
            resource_type: "mod".to_string(),
            mod_id: Some("pack_mod".to_string()),
            ..Default::default()
        },
        "modrinth",
        Some("proj_pack"),
        Some("ver_pack"),
    )
    .await
    .unwrap();

    apply_add_blob_with_state_now(
        &db,
        &paths,
        &inst.id,
        &game_dir,
        ContentDomain::Mods,
        "pack_mod.jar",
        &blob.sha256,
        false,
        "modpack",
        true,
        Some(true),
    )
    .await
    .unwrap();

    db.delete_fs_cache_entry(&inst.id, "mods/pack_mod.jar")
        .await
        .unwrap();

    let rep = sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .unwrap();
    assert_eq!(rep.scanned_files, 1);
    assert_eq!(
        rep.cache_hits, 1,
        "O(1) physical inode fast-path must hit with 0 re-hash"
    );
    assert_eq!(rep.newly_ingested, 0);

    let row = db
        .get_instance_file(&inst.id, "mods/pack_mod.jar")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.origin, "modpack");
    assert!(row.version_locked);
}

#[tokio::test]
async fn case_only_mod_extension_normalization_never_self_deletes_on_windows() {
    let (_dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_case", "CaseTest").await;

    let upper_jar = game_dir.join("mods/UPPERCASE.JAR");
    write_synthetic_fabric_mod_jar(&upper_jar, "uppermod", "1.0.0", 512);

    let sync_res = sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .expect("sync case-only .JAR -> .jar must not self-delete");
    assert_eq!(sync_res.newly_ingested, 1);

    let normalized = game_dir.join("mods/UPPERCASE.jar");
    assert!(normalized.is_file(), "UPPERCASE.jar must exist after sync");
    let files = db.list_instance_files(&inst.id).await.unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].relative_path, "mods/UPPERCASE.jar");
}

#[tokio::test]
async fn scoped_install_job_pin_protects_ingested_blobs_against_concurrent_gc_and_unpins_on_finish()
{
    let (dir, db, paths) = setup_test_env().await;
    let (inst, _game_dir) = create_test_instance(&db, &paths, "inst_pin", "ScopedPin").await;

    let sample = dir.path().join("inflight_mod.jar");
    write_synthetic_fabric_mod_jar(&sample, "inflight_mod", "1.2.3", 512);

    let pin = ScopedInstallJobPin::acquire(&db, Some(&inst.id), "test_scoped_import")
        .await
        .expect("acquire pin");
    assert!(!pin.job_id().is_empty());

    let (blob, _) = ingest_file_into_cas_with_provenance_and_pin(
        &db,
        &paths,
        &sample,
        ParsedBlobMetadata {
            resource_type: "mod".to_string(),
            mod_id: Some("inflight_mod".to_string()),
            ..Default::default()
        },
        "local_import",
        None,
        None,
        Some(pin.job_id()),
    )
    .await
    .expect("ingest pinned blob");

    // Verify `hold_cas_gc_read_guard` can be acquired concurrently by readers
    {
        let _read_guard_1 = hold_cas_gc_read_guard().await;
        let _read_guard_2 = hold_cas_gc_read_guard().await;
    }

    // While `ScopedInstallJobPin` is active, aggressive `gc_cas_blobs(0)` MUST NOT delete the blob!
    let gc_during = gc_cas_blobs(&db, &paths, 0).await.expect("gc during pin");
    assert_eq!(gc_during.deleted_blobs, 0);
    assert!(blob_path_for_sha256(&paths.store_dir, &blob.sha256).is_file());

    // Finish the scoped pin without linking to `instance_files` -> subsequent `gc_cas_blobs(0)` reclaims it!
    pin.finish(&db, true).await;
    assert!(!db.has_running_install_jobs().await.unwrap());

    let gc_after = gc_cas_blobs(&db, &paths, 0).await.expect("gc after unpin");
    assert_eq!(gc_after.deleted_blobs, 1);
    assert!(!blob_path_for_sha256(&paths.store_dir, &blob.sha256).exists());
}

#[tokio::test]
async fn case_only_rename_on_dev_ino_cache_hit_preserves_origin_and_version_locked() {
    let (dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) =
        create_test_instance(&db, &paths, "inst_case_prov", "CaseProvenance").await;

    let sample = dir.path().join("Sodium.jar");
    write_synthetic_fabric_mod_jar(&sample, "sodium", "0.5.8", 512);
    let (blob, _) = ingest_file_into_cas_with_provenance(
        &db,
        &paths,
        &sample,
        ParsedBlobMetadata {
            resource_type: "mod".to_string(),
            mod_id: Some("sodium".to_string()),
            ..Default::default()
        },
        "modrinth",
        Some("AANobbMI"),
        Some("ver_sodium"),
    )
    .await
    .unwrap();

    // Materialize `mods/Sodium.jar` with `origin = "modpack"` and `version_locked = true`
    // (which also populates `fs_file_cache` with its physical `(dev_id, ino)`!)
    apply_add_blob_with_state_now(
        &db,
        &paths,
        &inst.id,
        &game_dir,
        ContentDomain::Mods,
        "Sodium.jar",
        &blob.sha256,
        false,
        "modpack",
        true,
        Some(true),
    )
    .await
    .unwrap();

    // Case-only rename on disk: `mods/Sodium.jar` -> `mods/sodium.jar` (same physical `(dev_id, ino)`)
    rename_preserving_case_only_change(
        &game_dir.join("mods/Sodium.jar"),
        &game_dir.join("mods/sodium.jar"),
    )
    .expect("case-only rename");

    let rep = sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .expect("sync after case-only rename");
    assert_eq!(rep.cache_hits, 1);
    assert_eq!(rep.newly_ingested, 0);

    let files = db.list_instance_files(&inst.id).await.unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].relative_path, "mods/sodium.jar");
    assert_eq!(
        files[0].origin, "modpack",
        "case-only rename hitting (dev_id, ino) MUST preserve origin"
    );
    assert!(
        files[0].version_locked,
        "case-only rename hitting (dev_id, ino) MUST preserve version_locked"
    );
}

#[cfg(target_os = "windows")]
#[tokio::test]
async fn transient_windows_sharing_lock_never_poisons_fs_cache_or_evicts_instance_files() {
    use std::os::windows::fs::OpenOptionsExt;

    let (dir, db, paths) = setup_test_env().await;
    let (inst, game_dir) = create_test_instance(&db, &paths, "inst_winlock", "WinLock").await;

    let sample = dir.path().join("locked_mod.jar");
    write_synthetic_fabric_mod_jar(&sample, "locked_mod", "1.0.0", 512);
    let (blob, _) = ingest_file_into_cas_with_provenance(
        &db,
        &paths,
        &sample,
        ParsedBlobMetadata {
            resource_type: "mod".to_string(),
            mod_id: Some("locked_mod".to_string()),
            ..Default::default()
        },
        "modrinth",
        Some("proj_lock"),
        Some("ver_lock"),
    )
    .await
    .unwrap();

    // Materialize as decoupled writable Copy (`origin = "modpack"`, `version_locked = true`),
    // then touch the file on disk and clear `fs_file_cache` so `sync_instance_content` enters
    // the cache-miss parse/read path while an external process holds `share_mode(0)`!
    apply_add_blob_with_state_now(
        &db,
        &paths,
        &inst.id,
        &game_dir,
        ContentDomain::Mods,
        "locked_mod.jar",
        &blob.sha256,
        true,
        "modpack",
        true,
        Some(true),
    )
    .await
    .unwrap();

    let disk_jar = game_dir.join("mods/locked_mod.jar");
    write_synthetic_fabric_mod_jar(&disk_jar, "locked_mod", "1.0.1", 600);
    db.delete_fs_cache_entry(&inst.id, "mods/locked_mod.jar")
        .await
        .unwrap();

    // Hold an exclusive Windows handle (`dwShareMode = 0`) triggering `ERROR_SHARING_VIOLATION` (32)
    let exclusive_handle = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&disk_jar)
        .expect("open with share_mode(0)");

    let rep_locked = sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .expect("sync during sharing violation must not fail whole sync");
    assert_eq!(rep_locked.skipped_errors, 1);
    assert_eq!(
        rep_locked.removed_records, 0,
        "transiently locked file MUST NOT be deleted from instance_files!"
    );

    let still_tracked = db
        .get_instance_file(&inst.id, "mods/locked_mod.jar")
        .await
        .unwrap()
        .expect("instance_files row must survive transient sharing lock");
    assert_eq!(still_tracked.origin, "modpack");
    assert!(still_tracked.version_locked);

    let cached_entries = db.list_fs_cache_for_instance(&inst.id).await.unwrap();
    assert!(
        cached_entries.iter().all(|c| c.parse_error.is_none()),
        "transient ERROR_SHARING_VIOLATION must NEVER write a negative parse_error row into fs_file_cache!"
    );

    // Release exclusive lock -> next sync immediately ingests the updated jar with zero stale poison!
    drop(exclusive_handle);
    let rep_unlocked = sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .expect("sync after releasing handle");
    assert_eq!(rep_unlocked.newly_ingested, 1);
    assert_eq!(rep_unlocked.skipped_errors, 0);
}
