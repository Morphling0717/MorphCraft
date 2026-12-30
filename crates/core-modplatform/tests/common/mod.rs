#![allow(dead_code)]

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use core_db::{Database, InstanceRow};
use core_net::{MirrorPreference, NetClient};
use core_types::{
    BootstrapConfig, LaunchStorageMode, NetworkProxyConfig, ResolvedAppPaths, unix_timestamp_ms,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use zip::write::SimpleFileOptions;

pub async fn setup_test_env() -> (tempfile::TempDir, Database, ResolvedAppPaths, NetClient) {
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
    let net = NetClient::new(
        &NetworkProxyConfig::default(),
        MirrorPreference::SmartDomestic,
        8,
    )
    .expect("net");
    (dir, db, paths, net)
}

pub async fn create_test_instance(
    db: &Database,
    paths: &ResolvedAppPaths,
    id: &str,
    mc_version: &str,
    loader: &str,
) -> (InstanceRow, PathBuf) {
    let inst = InstanceRow {
        id: id.to_string(),
        name: format!("Inst-{id}"),
        mc_version: mc_version.to_string(),
        primary_loader: loader.to_string(),
        primary_loader_version: Some("0.16.10".to_string()),
        install_stage: "ready".to_string(),
        custom_game_dir: None,
        icon_path: None,
        bound_account_id: None,
        java_override_path: None,
        jvm_memory_mode: "auto".to_string(),
        jvm_max_mb: None,
        jvm_gc_preset: "g1gc_tuned".to_string(),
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
        created_at: unix_timestamp_ms() as i64,
    };
    db.create_instance_with_components(&inst, &[])
        .await
        .expect("create instance");
    let game_dir = paths.instances_dir.join(id).join(".minecraft");
    fs::create_dir_all(game_dir.join("mods")).unwrap();
    (inst, game_dir)
}

pub fn write_synthetic_mod_jar_bytes(
    mod_id: &str,
    version: &str,
    provides: &[&str],
    salt: &str,
) -> Vec<u8> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut cursor);
        let prov_json = serde_json::to_string(provides).unwrap();
        let meta = format!(
            r#"{{"schemaVersion":1,"id":"{mod_id}","name":"Mod {mod_id}","version":"{version}","provides":{prov_json}}}"#
        );
        w.start_file("fabric.mod.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(meta.as_bytes()).unwrap();
        w.start_file("payload.txt", SimpleFileOptions::default())
            .unwrap();
        w.write_all(format!("{mod_id}-{version}-{salt}").as_bytes())
            .unwrap();
        w.finish().unwrap();
    }
    cursor.into_inner()
}

pub fn write_synthetic_shader_zip(path: &Path, name: &str) {
    let f = File::create(path).unwrap();
    let mut w = zip::ZipWriter::new(f);
    w.start_file("shaders/gbuffers_terrain.fsh", SimpleFileOptions::default())
        .unwrap();
    w.write_all(format!("// shader {name}\nvoid main() {{}}").as_bytes())
        .unwrap();
    w.finish().unwrap();
}

pub async fn spawn_mock_http_server<F>(handler: F) -> (String, tokio::task::JoinHandle<()>)
where
    F: Fn(&str) -> (u16, &'static str, Vec<u8>) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let handler = Arc::new(handler);

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let h = handler.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let Ok(n) = socket.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let path = req_str
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                let (status, content_type, body) = h(path);
                let reason = match status {
                    200 => "OK",
                    404 => "Not Found",
                    _ => "Error",
                };
                let resp = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.write_all(&body).await;
            });
        }
    });
    (base_url, handle)
}
