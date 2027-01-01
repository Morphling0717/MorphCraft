use core_db::backup::backup_before_migration;
use core_db::{AccountRow, CasBlobRow, Database, InstanceFileRow, YggdrasilServerRow};
use core_types::AppError;

#[tokio::test]
async fn migrates_17_tables_fk_indexes_bidirectional_fks_and_restrict_guards() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_file = dir.path().join("db.sqlite");
    let backups_dir = dir.path().join("backups");

    let db = Database::connect_and_migrate(&db_file, &backups_dir)
        .await
        .expect("connect_and_migrate");

    let health = db.health_check().await.expect("health");
    assert_eq!(health.journal_mode.to_ascii_lowercase(), "wal");
    assert!(health.foreign_keys_enabled);
    assert_eq!(health.table_count, 18);

    for idx_name in [
        "idx_cas_blob_uris_blob",
        "idx_instance_snapshots_inst_created",
        "idx_install_jobs_instance",
        "idx_pending_mutations_instance",
        "idx_install_jobs_state_updated",
        "idx_cas_blobs_icon_sha1",
        "idx_instance_files_blob_link",
    ] {
        let exists: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?",
        )
        .bind(idx_name)
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!(exists, 1, "missing index {idx_name}");
    }

    db.set_setting("ui.geek_mode", &true).await.expect("set");
    let val: Option<bool> = db.get_setting("ui.geek_mode").await.expect("get");
    assert_eq!(val, Some(true));

    sqlx::query("INSERT INTO cas_blobs (sha256, sha1, file_size, resource_type, created_at) VALUES ('sha256_a', 'sha1_a', 1024, 'mod', 1)")
        .execute(db.pool())
        .await
        .expect("insert blob");
    sqlx::query("INSERT INTO instances (id, name, mc_version, created_at) VALUES ('inst_1', 'Test', '1.21.1', 1)")
        .execute(db.pool())
        .await
        .expect("insert instance");
    sqlx::query("INSERT INTO instance_snapshots (id, instance_id, trigger_reason, manifest_json, created_at) VALUES ('snap_1', 'inst_1', 'test', '{}', 1)")
        .execute(db.pool())
        .await
        .expect("insert snapshot");
    sqlx::query(
        "INSERT INTO snapshot_blob_refs (snapshot_id, blob_sha256) VALUES ('snap_1', 'sha256_a')",
    )
    .execute(db.pool())
    .await
    .expect("pin blob");

    let del_blob_err = sqlx::query("DELETE FROM cas_blobs WHERE sha256 = 'sha256_a'")
        .execute(db.pool())
        .await;
    assert!(del_blob_err.is_err(), "pinned blob must not be deletable");

    sqlx::query("DELETE FROM instances WHERE id = 'inst_1'")
        .execute(db.pool())
        .await
        .expect("delete instance");
    sqlx::query("DELETE FROM cas_blobs WHERE sha256 = 'sha256_a'")
        .execute(db.pool())
        .await
        .expect("unpinned blob must now be deletable");

    sqlx::query("INSERT INTO yggdrasil_servers (api_root, server_name, raw_metadata_json, updated_at) VALUES ('https://littleskin.cn/api/yggdrasil/', 'LittleSkin', '{}', 1)")
        .execute(db.pool())
        .await
        .expect("insert server");
    sqlx::query("INSERT INTO accounts (id, account_type, username, uuid, yggdrasil_api_root, created_at) VALUES ('acc_1', 'yggdrasil', 'Steve', '0000', 'https://littleskin.cn/api/yggdrasil/', 1)")
        .execute(db.pool())
        .await
        .expect("insert account");
    let del_srv_err = sqlx::query(
        "DELETE FROM yggdrasil_servers WHERE api_root = 'https://littleskin.cn/api/yggdrasil/'",
    )
    .execute(db.pool())
    .await;
    assert!(
        del_srv_err.is_err(),
        "server deletion must RESTRICT when accounts reference it"
    );
}

#[tokio::test]
async fn recovers_interrupted_jobs_on_startup_and_backs_up_existing_db() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_file = dir.path().join("db.sqlite");
    let backups_dir = dir.path().join("backups");

    {
        let db = Database::connect_and_migrate(&db_file, &backups_dir)
            .await
            .expect("init");
        sqlx::query("INSERT INTO install_jobs (id, job_kind, state, payload_json, updated_at) VALUES ('job_1', 'create_instance', 'running', '{}', 1)")
            .execute(db.pool())
            .await
            .expect("insert stale job");
        sqlx::query("INSERT INTO instances (id, name, mc_version, install_stage, created_at) VALUES ('inst_upd', 'Upgrading', '1.21.1', 'updating', 1)")
            .execute(db.pool())
            .await
            .expect("insert stale updating instance");
        let backup = backup_before_migration(db.pool(), &db_file, &backups_dir)
            .await
            .expect("backup");
        assert!(backup.is_some_and(|p| p.exists()));
    }

    let reopened = Database::connect_and_migrate(&db_file, &backups_dir)
        .await
        .expect("reopen");
    let state: String = sqlx::query_scalar("SELECT state FROM install_jobs WHERE id = 'job_1'")
        .fetch_one(reopened.pool())
        .await
        .expect("read job");
    assert_eq!(state, "interrupted");
    let stage: String =
        sqlx::query_scalar("SELECT install_stage FROM instances WHERE id = 'inst_upd'")
            .fetch_one(reopened.pool())
            .await
            .expect("read instance stage");
    assert_eq!(stage, "pending_runtime");
}

#[tokio::test]
async fn connects_and_migrates_when_path_contains_hash_and_cjk_chars() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tricky = dir.path().join("我的MC#1%20便携目录");
    std::fs::create_dir_all(&tricky).expect("mkdir");
    let db_file = tricky.join("db.sqlite");
    let backups_dir = tricky.join("backups");

    let db = Database::connect_and_migrate(&db_file, &backups_dir)
        .await
        .expect("must open SQLite file with # and CJK without URI truncation");
    let health = db.health_check().await.expect("health");
    assert_eq!(health.table_count, 18);
    assert!(db_file.is_file(), "db.sqlite must exist at exact path");
}

#[tokio::test]
async fn cas_provenance_coalesce_fastpath_enrichment_and_peer_sync_invalidation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db =
        Database::connect_and_migrate(&dir.path().join("db.sqlite"), &dir.path().join("backups"))
            .await
            .expect("migrate");

    let sha = "a".repeat(64);
    let mut blob = CasBlobRow {
        sha256: sha.clone(),
        sha1: "b".repeat(40),
        murmur2_fingerprint: Some(42),
        file_size: 1024,
        resource_type: "mod".to_string(),
        mod_id: Some("demo".to_string()),
        mod_name: Some("Demo".to_string()),
        mod_version: Some("1.0".to_string()),
        loader_flags: None,
        provided_mod_ids_json: None,
        mixin_configs_json: None,
        max_class_major: None,
        icon_sha1: None,
        upstream_source: Some("local_import".to_string()),
        upstream_project_id: None,
        upstream_file_id: None,
        created_at: 1000,
    };
    db.upsert_cas_blob(&blob).await.expect("insert local");

    // Fast-path enrichment upgrades local_import -> modrinth + records URI
    let enriched = db
        .enrich_cas_blob_provenance_and_pin(
            &sha,
            Some("modrinth"),
            Some("AANobbMI"),
            Some("ver_58"),
            &["https://cdn.modrinth.com/data/AANobbMI/versions/ver_58/sodium.jar".to_string()],
            None,
            2000,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(enriched.upstream_source.as_deref(), Some("modrinth"));
    assert_eq!(enriched.upstream_project_id.as_deref(), Some("AANobbMI"));
    assert_eq!(enriched.upstream_file_id.as_deref(), Some("ver_58"));

    // Subsequent upsert with same project_id and upstream_file_id = None MUST NOT wipe `ver_58`
    blob.upstream_source = Some("modrinth".to_string());
    blob.upstream_project_id = Some("AANobbMI".to_string());
    blob.upstream_file_id = None;
    blob.created_at = 3000;
    db.upsert_cas_blob(&blob).await.unwrap();
    let fetched = db.get_cas_blob(&sha).await.unwrap().unwrap();
    assert_eq!(fetched.upstream_file_id.as_deref(), Some("ver_58"));
    assert_eq!(fetched.created_at, 3000);

    // Instance peer_sync_fingerprint invalidates automatically on local content drift
    sqlx::query("INSERT INTO instances (id, name, mc_version, peer_sync_fingerprint, created_at) VALUES ('i1', 'I1', '1.20.1', 'room_fp_1', 1)")
        .execute(db.pool())
        .await
        .unwrap();
    assert_eq!(
        db.find_instances_by_peer_sync_fingerprint("room_fp_1")
            .await
            .unwrap()
            .len(),
        1
    );
    db.upsert_instance_file(&InstanceFileRow {
        instance_id: "i1".to_string(),
        relative_path: "mods/demo.jar".to_string(),
        blob_sha256: sha.clone(),
        link_mode: "hardlink".to_string(),
        enabled: true,
        origin: "user".to_string(),
        version_locked: false,
        updated_at: 4000,
    })
    .await
    .unwrap();
    assert!(
        db.find_instances_by_peer_sync_fingerprint("room_fp_1")
            .await
            .unwrap()
            .is_empty(),
        "local mod mutation must clear stale peer_sync_fingerprint"
    );

    // Pending mutation still blocks GC
    db.delete_instance_file("i1", "mods/demo.jar")
        .await
        .unwrap();
    let mid = db
        .enqueue_pending_mutation(
            "i1",
            &format!(r#"{{"kind":"addBlob","blobSha256":"{sha}"}}"#),
            5000,
        )
        .await
        .unwrap();
    assert!(!db.delete_cas_blob_if_unreferenced(&sha).await.unwrap());
    assert!(db.delete_pending_mutation("i1", mid).await.unwrap());
    assert!(db.delete_cas_blob_if_unreferenced(&sha).await.unwrap());
}

#[tokio::test]
async fn account_default_flag_survives_refresh_and_missing_id_and_restricts_server_delete() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db =
        Database::connect_and_migrate(&dir.path().join("db.sqlite"), &dir.path().join("backups"))
            .await
            .expect("migrate");

    db.upsert_yggdrasil_server(&YggdrasilServerRow {
        api_root: "https://example.com/api/yggdrasil/".to_string(),
        server_name: "Example".to_string(),
        raw_metadata_json: "{}".to_string(),
        non_email_login: false,
        updated_at: 1,
    })
    .await
    .unwrap();

    let acc1 = AccountRow {
        id: "acc_1".to_string(),
        account_type: "yggdrasil".to_string(),
        username: "PlayerOne".to_string(),
        uuid: "11111111111111111111111111111111".to_string(),
        login_identifier: Some("p1@example.com".to_string()),
        yggdrasil_api_root: Some("https://example.com/api/yggdrasil/".to_string()),
        skin_cache_path: None,
        offline_skin_json: None,
        is_default: true,
        created_at: 1,
    };
    let acc2 = AccountRow {
        id: "acc_2".to_string(),
        account_type: "offline".to_string(),
        username: "Steve".to_string(),
        uuid: "22222222222222222222222222222222".to_string(),
        login_identifier: None,
        yggdrasil_api_root: None,
        skin_cache_path: None,
        offline_skin_json: None,
        is_default: false,
        created_at: 2,
    };
    db.upsert_account(&acc1).await.unwrap();
    db.upsert_account(&acc2).await.unwrap();

    let mut updated1 = acc1.clone();
    updated1.username = "PlayerOneRenamed".to_string();
    updated1.is_default = false;
    db.upsert_account(&updated1).await.unwrap();
    assert_eq!(db.get_default_account().await.unwrap().unwrap().id, "acc_1");

    assert!(matches!(
        db.set_default_account("nonexistent").await,
        Err(AppError::Validation(_))
    ));
    assert_eq!(db.get_default_account().await.unwrap().unwrap().id, "acc_1");

    let found = db
        .find_account_by_identity(
            "yggdrasil",
            "11111111111111111111111111111111",
            Some("https://example.com/api/yggdrasil/"),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.id, "acc_1");

    assert!(matches!(
        db.delete_yggdrasil_server("https://example.com/api/yggdrasil/")
            .await,
        Err(AppError::Validation(_))
    ));
}

#[tokio::test]
async fn read_pool_never_stalls_behind_active_write_transaction_and_single_pass_stats_match() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db =
        Database::connect_and_migrate(&dir.path().join("db.sqlite"), &dir.path().join("backups"))
            .await
            .expect("migrate");

    let sha_a = "1".repeat(64);
    let sha_b = "2".repeat(64);
    for (sha, size) in [(&sha_a, 1000i64), (&sha_b, 2500i64)] {
        db.upsert_cas_blob(&CasBlobRow {
            sha256: sha.clone(),
            sha1: "f".repeat(40),
            murmur2_fingerprint: None,
            file_size: size,
            resource_type: "mod".to_string(),
            mod_id: None,
            mod_name: None,
            mod_version: None,
            loader_flags: None,
            provided_mod_ids_json: None,
            mixin_configs_json: None,
            max_class_major: None,
            icon_sha1: None,
            upstream_source: None,
            upstream_project_id: None,
            upstream_file_id: None,
            created_at: 100,
        })
        .await
        .unwrap();
    }

    sqlx::query("INSERT INTO instances (id, name, mc_version, created_at) VALUES ('i_a', 'A', '1.21.4', 1), ('i_b', 'B', '1.21.4', 2)")
        .execute(db.pool())
        .await
        .unwrap();

    db.upsert_instance_file(&InstanceFileRow {
        instance_id: "i_a".to_string(),
        relative_path: "mods/a.jar".to_string(),
        blob_sha256: sha_a.clone(),
        link_mode: "hardlink".to_string(),
        enabled: true,
        origin: "user".to_string(),
        version_locked: false,
        updated_at: 1,
    })
    .await
    .unwrap();
    db.upsert_instance_file(&InstanceFileRow {
        instance_id: "i_b".to_string(),
        relative_path: "mods/a.jar".to_string(),
        blob_sha256: sha_a.clone(),
        link_mode: "hardlink".to_string(),
        enabled: true,
        origin: "user".to_string(),
        version_locked: false,
        updated_at: 1,
    })
    .await
    .unwrap();

    // Hold an active `BEGIN IMMEDIATE` write lock on `write_pool` while `read_pool` runs UI queries!
    let mut active_write_tx = db.begin_immediate().await.expect("begin_immediate");
    sqlx::query(
        "INSERT INTO app_settings (key, value_json, updated_at) VALUES ('in_tx', 'true', 1)",
    )
    .execute(&mut *active_write_tx)
    .await
    .unwrap();

    let stats = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        db.get_cas_storage_stats(),
    )
    .await
    .expect("read_pool must never block behind write_pool BEGIN IMMEDIATE")
    .expect("stats ok");

    assert_eq!(stats.unique_blobs, 2);
    assert_eq!(stats.physical_bytes, 3500);
    assert_eq!(stats.instance_links_count, 2);
    assert_eq!(stats.logical_instance_bytes, 2000);
    assert_eq!(stats.hardlinked_files_count, 2);
    assert_eq!(stats.saved_bytes, 1000);
    assert_eq!(stats.unreferenced_blobs_count, 1);
    assert_eq!(stats.unreferenced_bytes, 2500);

    active_write_tx.rollback().await.unwrap();
}
