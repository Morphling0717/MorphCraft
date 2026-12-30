mod common;

use std::fs;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use core_net::{MirrorPreference, NetClient};
use core_p2p::{
    BlobChunkRequest, BoxChunkFuture, ExecuteP2pSyncReq, HostFileSyncProvider, P2pChunkFetcher,
    PROTO_BLOB_CHUNK_V1, PROTO_ROOM_MANIFEST_V1, ROOM_MANIFEST_SCHEMA_VERSION, RoomComponentSpec,
    RoomSyncFileEntry, RoomSyncManifest, STATUS_FORBIDDEN, ScaffoldingClient,
    ScaffoldingPlayerProfile, ScaffoldingServer, ScaffoldingServerState, build_host_room_manifest,
    compute_manifest_fingerprint, ensure_no_symlink_along_ancestors, execute_p2p_environment_sync,
    preview_p2p_environment_sync, validate_p2p_sync_relative_path, validate_room_manifest,
};
use core_storage::{gc_cas_blobs, import_local_paths_to_instance, rollback_instance_snapshot};
use core_types::{InstanceLockManager, NetworkProxyConfig};
use tokio::net::TcpStream;

use common::{LoopbackChunkFetcher, create_instance, setup_workspace, write_synthetic_mod_jar};

#[test]
fn red_team_five_gate_zero_trust_sandbox() {
    let hostile_paths = [
        "",
        "../mods/evil.jar",
        "mods/../../evil.jar",
        "config\\a.toml",
        "C:/Windows/System32/evil.dll",
        "options.txt",
        "servers.dat",
        "saves/Hardcore/level.dat",
        "screenshots/secret.png",
        "journeymap/data.json",
        "xaero/world.dat",
        "config/payload.EXE",
        "kubejs/startup_scripts/hack.BaT",
        "config/run.ps1",
        "config/evil.jar",
        "scripts/shell.sh",
        "mods/nested/sub.jar",
        "kubejs/cache/temp.json",
        "config/CON.toml",
        "config/no_extension",
        "unknown_dir/foo.txt",
    ];
    for p in hostile_paths {
        assert!(
            validate_p2p_sync_relative_path(p).is_err(),
            "hostile path MUST be rejected: {p}"
        );
    }

    for ok in [
        "mods/sodium-0.5.8.jar",
        "resourcepacks/faithful.zip",
        "shaderpacks/complementary.zip",
        "shaderpacks/complementary.zip.txt",
        "config/sodium-options.json",
        "defaultconfigs/create-server.toml",
        "kubejs/server_scripts/recipes.js",
        "scripts/crafttweaker.zs",
    ] {
        assert!(
            validate_p2p_sync_relative_path(ok).is_ok(),
            "legitimate path must be allowed: {ok}"
        );
    }

    let valid_sha256 = "a".repeat(64);
    let valid_sha1 = "b".repeat(40);
    let collision_files = vec![
        RoomSyncFileEntry {
            relative_path: "config/Test.toml".to_string(),
            sha256: valid_sha256.clone(),
            sha1: valid_sha1.clone(),
            murmur2_fingerprint: None,
            file_size: 16,
            is_cas_domain: false,
        },
        RoomSyncFileEntry {
            relative_path: "config/test.toml".to_string(),
            sha256: valid_sha256.clone(),
            sha1: valid_sha1.clone(),
            murmur2_fingerprint: None,
            file_size: 16,
            is_cas_domain: false,
        },
    ];
    let fp =
        compute_manifest_fingerprint("1.20.1", "fabric", Some("0.16.10"), &[], &collision_files);
    let manifest_collision = RoomSyncManifest {
        schema_version: ROOM_MANIFEST_SCHEMA_VERSION,
        instance_name: "EvilPack".to_string(),
        mc_version: "1.20.1".to_string(),
        primary_loader: "fabric".to_string(),
        primary_loader_version: Some("0.16.10".to_string()),
        components: vec![],
        files: collision_files,
        fingerprint_sha256: fp,
    };
    assert!(validate_room_manifest(&manifest_collision).is_err());

    let good_entry = RoomSyncFileEntry {
        relative_path: "config/ok.toml".to_string(),
        sha256: valid_sha256,
        sha1: valid_sha1,
        murmur2_fingerprint: None,
        file_size: 32,
        is_cas_domain: false,
    };
    let mut bad_fp_manifest = RoomSyncManifest {
        schema_version: ROOM_MANIFEST_SCHEMA_VERSION,
        instance_name: "Pack".to_string(),
        mc_version: "1.20.1".to_string(),
        primary_loader: "vanilla".to_string(),
        primary_loader_version: None,
        components: vec![RoomComponentSpec {
            uid: "net.minecraft".to_string(),
            version: "1.20.1".to_string(),
            enabled: true,
        }],
        files: vec![good_entry],
        fingerprint_sha256: "0".repeat(64),
    };
    assert!(validate_room_manifest(&bad_fp_manifest).is_err());

    bad_fp_manifest.files[0].sha256 = "not-a-valid-sha256".to_string();
    assert!(validate_room_manifest(&bad_fp_manifest).is_err());

    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside_secret");
    let game_dir = tmp.path().join("instance_mc");
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(&game_dir).unwrap();
    let link_config = game_dir.join("config");

    #[cfg(windows)]
    let created_link = std::process::Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &link_config.to_string_lossy(),
            &outside.to_string_lossy(),
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    #[cfg(unix)]
    let created_link = std::os::unix::fs::symlink(&outside, &link_config).is_ok();

    if created_link {
        assert!(ensure_no_symlink_along_ancestors(&game_dir, "config/escape.toml").is_err());
    }
}

#[tokio::test]
async fn end_to_end_differential_sync_cas_hit_p2p_chunks_snapshot_rollback_and_fingerprint() {
    let (host_dir, host_db, host_paths) = setup_workspace().await;
    let (guest_dir, guest_db, guest_paths) = setup_workspace().await;
    let locks = InstanceLockManager::new();
    let net = NetClient::new(
        &NetworkProxyConfig::default(),
        MirrorPreference::SmartDomestic,
        8,
    )
    .unwrap();

    let (host_inst, host_gdir) =
        create_instance(&host_db, &host_paths, "host_inst", "HostModpack").await;
    let shared_jar_src = host_dir.path().join("shared_sodium.jar");
    let custom_jar_src = host_dir.path().join("host_custom_magic.jar");
    write_synthetic_mod_jar(&shared_jar_src, "sodium", "0.5.8", 0x5A, 4096);
    write_synthetic_mod_jar(&custom_jar_src, "custom_magic", "1.0.0", 0xC3, 4096);

    import_local_paths_to_instance(
        &host_db,
        &host_paths,
        &host_inst,
        &host_gdir,
        vec![
            shared_jar_src.display().to_string(),
            custom_jar_src.display().to_string(),
        ],
        false,
        None,
    )
    .await
    .expect("import host mods");

    fs::create_dir_all(host_gdir.join("config")).unwrap();
    let large_config: String = (0..8000)
        .map(|i| format!("rule_{i:04} = \"balanced_value_{i:04}\"\n"))
        .collect();
    assert!(large_config.len() > 256 * 1024);
    fs::write(host_gdir.join("config/balance.toml"), &large_config).unwrap();

    fs::create_dir_all(host_gdir.join("kubejs/server_scripts")).unwrap();
    fs::write(
        host_gdir.join("kubejs/server_scripts/recipes.js"),
        "ServerEvents.recipes(e => {});\n",
    )
    .unwrap();

    fs::create_dir_all(host_gdir.join("saves/HostPrivateWorld")).unwrap();
    fs::write(
        host_gdir.join("saves/HostPrivateWorld/level.dat"),
        b"SECRET_HOST_SAVE",
    )
    .unwrap();
    fs::write(host_gdir.join("options.txt"), "host_secret_option:1\n").unwrap();

    let (manifest, allowlist, canonical_host_gdir) =
        build_host_room_manifest(&host_db, &host_paths, &host_inst.id)
            .await
            .expect("build host manifest");
    assert!(
        !manifest
            .files
            .iter()
            .any(|f| f.relative_path.contains("saves/") || f.relative_path == "options.txt")
    );
    let provider = Arc::new(
        HostFileSyncProvider::new(
            manifest.clone(),
            allowlist,
            &canonical_host_gdir,
            &host_paths,
        )
        .unwrap(),
    );

    let scaf_state = Arc::new(ScaffoldingServerState::new(
        ScaffoldingPlayerProfile {
            name: "Host".to_string(),
            machine_id: "h1".to_string(),
            vendor: "MorphCraft".to_string(),
            kind: "HOST".to_string(),
            easytier_id: None,
        },
        0,
    ));
    scaf_state.set_sync_provider(Some(provider));
    let scaf_server = ScaffoldingServer::start(scaf_state).await.unwrap();

    let mut probe = ScaffoldingClient::new(
        TcpStream::connect((Ipv4Addr::LOCALHOST, scaf_server.port()))
            .await
            .unwrap(),
    );
    let exts = probe.negotiate_protocols().await.unwrap();
    assert!(exts.iter().any(|e| e == PROTO_ROOM_MANIFEST_V1));
    assert!(exts.iter().any(|e| e == PROTO_BLOB_CHUNK_V1));
    let raw_manifest = probe.fetch_room_manifest_raw().await.unwrap();
    let fetched_manifest: RoomSyncManifest = serde_json::from_slice(&raw_manifest).unwrap();
    assert_eq!(
        fetched_manifest.fingerprint_sha256,
        manifest.fingerprint_sha256
    );

    let (forb_status, _) = probe
        .request(
            PROTO_BLOB_CHUNK_V1,
            &serde_json::to_vec(&BlobChunkRequest {
                relative_path: "saves/HostPrivateWorld/level.dat".to_string(),
                offset: 0,
                max_bytes: 1024,
            })
            .unwrap(),
            4096,
        )
        .await
        .unwrap();
    assert_eq!(forb_status, STATUS_FORBIDDEN);

    let (guest_inst, guest_gdir) =
        create_instance(&guest_db, &guest_paths, "guest_inst", "GuestExisting").await;
    let guest_old_jar = guest_dir.path().join("old_obsolete.jar");
    write_synthetic_mod_jar(&guest_old_jar, "old_obsolete", "0.1.0", 0x11, 1024);

    let (seed_inst, seed_gdir) =
        create_instance(&guest_db, &guest_paths, "guest_other", "OtherPack").await;
    import_local_paths_to_instance(
        &guest_db,
        &guest_paths,
        &seed_inst,
        &seed_gdir,
        vec![shared_jar_src.display().to_string()],
        false,
        None,
    )
    .await
    .unwrap();

    import_local_paths_to_instance(
        &guest_db,
        &guest_paths,
        &guest_inst,
        &guest_gdir,
        vec![guest_old_jar.display().to_string()],
        false,
        None,
    )
    .await
    .unwrap();

    fs::create_dir_all(guest_gdir.join("config")).unwrap();
    fs::write(guest_gdir.join("config/balance.toml"), "OLD_CONFIG\n").unwrap();
    fs::create_dir_all(guest_gdir.join("kubejs/server_scripts")).unwrap();
    fs::write(
        guest_gdir.join("kubejs/server_scripts/obsolete_guest_only.js"),
        "console.log('old');\n",
    )
    .unwrap();
    fs::create_dir_all(guest_gdir.join("saves/GuestHardcore")).unwrap();
    fs::write(
        guest_gdir.join("saves/GuestHardcore/level.dat"),
        b"GUEST_PRECIOUS_WORLD",
    )
    .unwrap();
    fs::write(guest_gdir.join("options.txt"), "fov:90\n").unwrap();

    let preview = preview_p2p_environment_sync(
        &guest_db,
        &guest_paths,
        &net,
        None,
        &fetched_manifest,
        Some(&guest_inst.id),
        true,
    )
    .await
    .expect("preview sync");
    assert_eq!(preview.cas_reusable_files, 1);
    assert_eq!(preview.unverified_custom_jars.len(), 1);
    assert_eq!(preview.to_remove_files, 1);
    assert!(!preview.already_synced);

    let fetcher = Arc::new(LoopbackChunkFetcher {
        scaffolding_port: scaf_server.port(),
    });

    let blocked = execute_p2p_environment_sync(
        &guest_db,
        &guest_paths,
        &net,
        &locks,
        None,
        &fetched_manifest,
        &ExecuteP2pSyncReq {
            target_instance_id: Some(guest_inst.id.clone()),
            new_instance_name: None,
            allow_unverified_jars: false,
            prepare_game_runtime: false,
        },
        fetcher.clone(),
        |_| false,
        None,
        true,
    )
    .await;
    assert!(blocked.is_err());

    let result = execute_p2p_environment_sync(
        &guest_db,
        &guest_paths,
        &net,
        &locks,
        None,
        &fetched_manifest,
        &ExecuteP2pSyncReq {
            target_instance_id: Some(guest_inst.id.clone()),
            new_instance_name: None,
            allow_unverified_jars: true,
            prepare_game_runtime: false,
        },
        fetcher,
        |_| false,
        None,
        true,
    )
    .await
    .expect("execute sync");

    assert!(!result.created_new_instance);
    assert_eq!(result.cas_reused_files, 1);
    assert_eq!(result.p2p_transferred_files, 3);
    assert_eq!(result.removed_files, 1);
    let snap_id = result.backup_snapshot_id.expect("pre-sync snapshot");

    assert!(guest_gdir.join("mods/shared_sodium.jar").is_file());
    assert!(guest_gdir.join("mods/host_custom_magic.jar").is_file());
    assert!(!guest_gdir.join("mods/old_obsolete.jar").exists());
    assert!(
        !guest_gdir
            .join("kubejs/server_scripts/obsolete_guest_only.js")
            .exists(),
        "stale kubejs script not in host manifest MUST be pruned!"
    );
    assert_eq!(
        fs::read_to_string(guest_gdir.join("config/balance.toml")).unwrap(),
        large_config
    );
    assert_eq!(
        fs::read_to_string(guest_gdir.join("kubejs/server_scripts/recipes.js")).unwrap(),
        "ServerEvents.recipes(e => {});\n"
    );
    assert_eq!(
        fs::read(guest_gdir.join("saves/GuestHardcore/level.dat")).unwrap(),
        b"GUEST_PRECIOUS_WORLD"
    );
    assert_eq!(
        fs::read_to_string(guest_gdir.join("options.txt")).unwrap(),
        "fov:90\n"
    );

    let preview2 = preview_p2p_environment_sync(
        &guest_db,
        &guest_paths,
        &net,
        None,
        &fetched_manifest,
        None,
        true,
    )
    .await
    .expect("second preview");
    assert!(preview2.already_synced);

    rollback_instance_snapshot(
        &guest_db,
        &guest_paths,
        &guest_inst,
        &guest_gdir,
        &snap_id,
        false,
    )
    .await
    .expect("rollback pre-sync backup");
    assert!(guest_gdir.join("mods/old_obsolete.jar").is_file());
    assert!(!guest_gdir.join("mods/host_custom_magic.jar").exists());
    assert!(
        guest_gdir
            .join("kubejs/server_scripts/obsolete_guest_only.js")
            .is_file()
    );
    assert_eq!(
        fs::read_to_string(guest_gdir.join("config/balance.toml")).unwrap(),
        "OLD_CONFIG\n"
    );
}

struct GcRacingChunkFetcher {
    scaffolding_port: u16,
    guest_db: core_db::Database,
    guest_paths: core_types::ResolvedAppPaths,
}

impl P2pChunkFetcher for GcRacingChunkFetcher {
    fn fetch_chunk<'a>(&'a self, req: BlobChunkRequest) -> BoxChunkFuture<'a> {
        Box::pin(async move {
            // When fetching the config file AFTER the CAS mod JAR has already been ingested into CAS
            // (but BEFORE `instance_files` are committed), run aggressive `gc_cas_blobs(..., 0)`!
            if req.relative_path.starts_with("config/") {
                let _ = gc_cas_blobs(&self.guest_db, &self.guest_paths, 0).await;
            }
            let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, self.scaffolding_port))
                .await
                .map_err(|e| core_types::AppError::io("loopback connect", e))?;
            let mut client = ScaffoldingClient::new(stream);
            tokio::time::sleep(Duration::from_millis(10)).await;
            client.fetch_blob_chunk(&req).await
        })
    }
}

#[tokio::test]
async fn p2p_sync_survives_concurrent_aggressive_cas_gc_and_marks_new_instance_pending_runtime() {
    let (host_dir, host_db, host_paths) = setup_workspace().await;
    let (_guest_dir, guest_db, guest_paths) = setup_workspace().await;
    let locks = InstanceLockManager::new();
    let net = NetClient::new(
        &NetworkProxyConfig::default(),
        MirrorPreference::SmartDomestic,
        4,
    )
    .unwrap();

    let (host_inst, host_gdir) =
        create_instance(&host_db, &host_paths, "host_gc_race", "HostGcPack").await;
    let custom_jar = host_dir.path().join("gc_race_mod.jar");
    write_synthetic_mod_jar(&custom_jar, "gcracemod", "1.0.0", 0x77, 2048);
    import_local_paths_to_instance(
        &host_db,
        &host_paths,
        &host_inst,
        &host_gdir,
        vec![custom_jar.display().to_string()],
        false,
        None,
    )
    .await
    .unwrap();
    fs::create_dir_all(host_gdir.join("config")).unwrap();
    fs::write(host_gdir.join("config/race.toml"), "safe = true\n").unwrap();

    let (manifest, allowlist, canon_host_gdir) =
        build_host_room_manifest(&host_db, &host_paths, &host_inst.id)
            .await
            .unwrap();
    let provider = Arc::new(
        HostFileSyncProvider::new(manifest.clone(), allowlist, &canon_host_gdir, &host_paths)
            .unwrap(),
    );
    let scaf_state = Arc::new(ScaffoldingServerState::new(
        ScaffoldingPlayerProfile {
            name: "Host".to_string(),
            machine_id: "h-gc".to_string(),
            vendor: "MorphCraft".to_string(),
            kind: "HOST".to_string(),
            easytier_id: None,
        },
        0,
    ));
    scaf_state.set_sync_provider(Some(provider));
    let scaf_server = ScaffoldingServer::start(scaf_state).await.unwrap();

    let fetcher = Arc::new(GcRacingChunkFetcher {
        scaffolding_port: scaf_server.port(),
        guest_db: guest_db.clone(),
        guest_paths: guest_paths.clone(),
    });

    let res = execute_p2p_environment_sync(
        &guest_db,
        &guest_paths,
        &net,
        &locks,
        None,
        &manifest,
        &ExecuteP2pSyncReq {
            target_instance_id: None,
            new_instance_name: Some("GuestNewSynced".to_string()),
            allow_unverified_jars: true,
            prepare_game_runtime: false,
        },
        fetcher,
        |_| false,
        None,
        true,
    )
    .await
    .expect("ScopedInstallJobPin MUST protect newly ingested P2P blobs against concurrent gc_cas_blobs(0)!");

    assert!(res.created_new_instance);
    let created = guest_db
        .get_instance(&res.instance_id)
        .await
        .unwrap()
        .expect("new instance row");
    assert_eq!(
        created.install_stage, "pending_runtime",
        "new P2P-synced instance with prepare_game_runtime=false MUST be marked pending_runtime!"
    );
    assert_eq!(
        created.peer_sync_fingerprint.as_deref(),
        Some(manifest.fingerprint_sha256.as_str())
    );
}
