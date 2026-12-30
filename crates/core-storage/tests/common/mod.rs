#![allow(dead_code)]

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use core_db::{Database, InstanceRow};
use core_types::{BootstrapConfig, LaunchStorageMode, ResolvedAppPaths, unix_timestamp_ms};
use zip::write::SimpleFileOptions;

pub fn build_paths_at(exe_dir: &Path, root: &Path) -> ResolvedAppPaths {
    ResolvedAppPaths {
        mode: LaunchStorageMode::Portable,
        exe_dir: exe_dir.to_path_buf(),
        bootstrap_dir: root.to_path_buf(),
        bootstrap_file: root.join("bootstrap.json"),
        data_dir: root.to_path_buf(),
        canonical_data_dir: root.to_path_buf(),
        db_file: root.join("db.sqlite"),
        backups_dir: root.join("backups"),
        store_dir: root.join("store"),
        instances_dir: root.join("instances"),
        logs_dir: root.join("logs"),
        bootstrap_config: BootstrapConfig::default(),
    }
}

pub async fn setup_test_env() -> (tempfile::TempDir, Database, ResolvedAppPaths) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("launcher_data");
    let paths = build_paths_at(dir.path(), &root);
    fs::create_dir_all(&paths.store_dir).unwrap();
    fs::create_dir_all(&paths.instances_dir).unwrap();
    fs::create_dir_all(&paths.backups_dir).unwrap();
    let db = Database::connect_and_migrate(&paths.db_file, &paths.backups_dir)
        .await
        .expect("migrate");
    (dir, db, paths)
}

pub async fn create_test_instance(
    db: &Database,
    paths: &ResolvedAppPaths,
    id: &str,
    name: &str,
) -> (InstanceRow, PathBuf) {
    create_test_instance_with_peer_fp(db, paths, id, name, None).await
}

pub async fn create_test_instance_with_peer_fp(
    db: &Database,
    paths: &ResolvedAppPaths,
    id: &str,
    name: &str,
    peer_sync_fingerprint: Option<&str>,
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
        extra_jvm_args: None,
        gpu_preference: "high_performance".to_string(),
        ime_guard_policy: "default".to_string(),
        pre_load_hook: None,
        pre_launch_hook: None,
        wrapper_command: None,
        post_exit_hook: None,
        post_exit_policy: "keep_open".to_string(),
        modpack_meta_json: None,
        peer_sync_fingerprint: peer_sync_fingerprint.map(ToString::to_string),
        registered_shortcuts_json: None,
        last_exit_abnormal: false,
        last_played_at: None,
        total_playtime_sec: 0,
        created_at: now,
    };
    db.create_instance_with_components(&inst, &[])
        .await
        .expect("insert instance");
    let game_dir = paths.instances_dir.join(id).join(".minecraft");
    fs::create_dir_all(game_dir.join("mods")).unwrap();
    (inst, game_dir)
}

pub fn write_synthetic_fabric_mod_jar(path: &Path, mod_id: &str, version: &str, pad_bytes: usize) {
    let f = File::create(path).expect("create jar");
    let mut w = zip::ZipWriter::new(f);
    let json = format!(
        r#"{{"schemaVersion":1,"id":"{mod_id}","name":"Synthetic {mod_id}","version":"{version}"}}"#
    );
    w.start_file("fabric.mod.json", SimpleFileOptions::default())
        .unwrap();
    w.write_all(json.as_bytes()).unwrap();
    let payload: Vec<u8> = (0..pad_bytes)
        .map(|i| ((i.wrapping_mul(31) ^ mod_id.len()) & 0xFF) as u8)
        .collect();
    w.start_file("assets/payload.bin", SimpleFileOptions::default())
        .unwrap();
    w.write_all(&payload).unwrap();
    w.finish().unwrap();
}
