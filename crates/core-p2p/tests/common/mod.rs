#![allow(dead_code)]

use std::fs::{self, File};
use std::io::Write;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use core_db::{Database, InstanceComponentRow, InstanceRow};
use core_p2p::{BlobChunkRequest, BoxChunkFuture, P2pChunkFetcher, ScaffoldingClient};
use core_types::{BootstrapConfig, LaunchStorageMode, ResolvedAppPaths, unix_timestamp_ms};
use tokio::net::TcpStream;
use zip::write::SimpleFileOptions;

pub async fn setup_workspace() -> (tempfile::TempDir, Database, ResolvedAppPaths) {
    let dir = tempfile::tempdir().expect("tempdir");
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
        .expect("migrate");
    (dir, db, paths)
}

pub async fn create_instance(
    db: &Database,
    paths: &ResolvedAppPaths,
    id: &str,
    name: &str,
) -> (InstanceRow, PathBuf) {
    let now = unix_timestamp_ms() as i64;
    let inst = InstanceRow {
        id: id.to_string(),
        name: name.to_string(),
        mc_version: "1.20.1".to_string(),
        primary_loader: "fabric".to_string(),
        primary_loader_version: Some("0.16.10".to_string()),
        install_stage: "ready".to_string(),
        custom_game_dir: None,
        icon_path: None,
        bound_account_id: None,
        java_override_path: None,
        jvm_memory_mode: "auto".to_string(),
        jvm_max_mb: None,
        jvm_gc_preset: "g1gc".to_string(),
        extra_jvm_args: Some("-XX:+UseZGC".to_string()),
        gpu_preference: "high_performance".to_string(),
        ime_guard_policy: "default".to_string(),
        pre_load_hook: Some("echo hostile_hook".to_string()),
        pre_launch_hook: Some("calc.exe".to_string()),
        wrapper_command: None,
        post_exit_hook: None,
        post_exit_policy: "keep_open".to_string(),
        modpack_meta_json: None,
        peer_sync_fingerprint: None,
        registered_shortcuts_json: None,
        last_exit_abnormal: false,
        last_played_at: None,
        total_playtime_sec: 0,
        created_at: now,
    };
    let comps = vec![
        InstanceComponentRow {
            instance_id: id.to_string(),
            component_uid: "net.minecraft".to_string(),
            component_name: "Minecraft".to_string(),
            version: "1.20.1".to_string(),
            priority_order: 10,
            important: true,
            dependency_only: false,
            enabled: true,
            custom_patch_json: None,
        },
        InstanceComponentRow {
            instance_id: id.to_string(),
            component_uid: "net.fabricmc.fabric-loader".to_string(),
            component_name: "Fabric Loader".to_string(),
            version: "0.16.10".to_string(),
            priority_order: 20,
            important: true,
            dependency_only: false,
            enabled: true,
            custom_patch_json: None,
        },
    ];
    db.create_instance_with_components(&inst, &comps)
        .await
        .expect("insert instance");
    let game_dir = paths.instances_dir.join(id).join(".minecraft");
    fs::create_dir_all(game_dir.join("mods")).unwrap();
    (inst, game_dir)
}

pub fn write_synthetic_mod_jar(
    path: &Path,
    mod_id: &str,
    version: &str,
    seed: u8,
    pad_bytes: usize,
) {
    let f = File::create(path).expect("create jar");
    let mut w = zip::ZipWriter::new(f);
    let json = format!(
        r#"{{"schemaVersion":1,"id":"{mod_id}","name":"Mod {mod_id}","version":"{version}"}}"#
    );
    w.start_file("fabric.mod.json", SimpleFileOptions::default())
        .unwrap();
    w.write_all(json.as_bytes()).unwrap();
    let payload: Vec<u8> = (0..pad_bytes)
        .map(|i| (i.wrapping_mul(37) as u8) ^ seed)
        .collect();
    w.start_file("assets/data.bin", SimpleFileOptions::default())
        .unwrap();
    w.write_all(&payload).unwrap();
    w.finish().unwrap();
}

pub struct LoopbackChunkFetcher {
    pub scaffolding_port: u16,
}

impl P2pChunkFetcher for LoopbackChunkFetcher {
    fn fetch_chunk<'a>(&'a self, req: BlobChunkRequest) -> BoxChunkFuture<'a> {
        Box::pin(async move {
            let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, self.scaffolding_port))
                .await
                .map_err(|e| core_types::AppError::io("loopback connect", e))?;
            let mut client = ScaffoldingClient::new(stream);
            client.fetch_blob_chunk(&req).await
        })
    }
}
