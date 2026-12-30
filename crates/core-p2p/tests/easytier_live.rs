mod common;

use std::fs;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use core_net::{MirrorPreference, NetClient};
use core_p2p::{CreateHostRoomReq, P2pRoomManager, P2pRoomPhase};
use core_storage::import_local_paths_to_instance;
use core_types::NetworkProxyConfig;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use common::{create_instance, setup_workspace, write_synthetic_mod_jar};

#[tokio::test]
#[ignore = "requires live internet to download EasyTier v2.7.2 and connect via public EasyTier nodes"]
async fn live_real_easytier_dual_node_no_tun() {
    let (host_dir, host_db, mut host_paths) = setup_workspace().await;
    let (_guest_dir, guest_db, mut guest_paths) = setup_workspace().await;

    let shared_store =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/p2p_live_easytier_store");
    fs::create_dir_all(&shared_store).unwrap();
    host_paths.store_dir = shared_store.clone();
    guest_paths.store_dir = shared_store;

    let net = NetClient::new(
        &NetworkProxyConfig::default(),
        MirrorPreference::SmartDomestic,
        8,
    )
    .unwrap();

    let (host_inst, host_gdir) =
        create_instance(&host_db, &host_paths, "live_host_inst", "LiveHostPack").await;
    let mod_jar = host_dir.path().join("live_test_mod.jar");
    write_synthetic_mod_jar(&mod_jar, "livemod", "1.0.0", 0x42, 2048);
    import_local_paths_to_instance(
        &host_db,
        &host_paths,
        &host_inst,
        &host_gdir,
        vec![mod_jar.display().to_string()],
        false,
        None,
    )
    .await
    .unwrap();
    fs::create_dir_all(host_gdir.join("config")).unwrap();
    fs::write(
        host_gdir.join("config/live_sync.toml"),
        "difficulty = \"hard\"\n",
    )
    .unwrap();

    let fake_mc = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let fake_mc_port = fake_mc.local_addr().unwrap().port();
    let mc_srv_task = tokio::spawn(async move {
        if let Ok((mut s, _)) = fake_mc.accept().await {
            let mut buf = [0u8; 64];
            if let Ok(n) = s.read(&mut buf).await {
                let mut reply = b"MC_ECHO:".to_vec();
                reply.extend_from_slice(&buf[..n]);
                let _ = s.write_all(&reply).await;
            }
        }
    });

    let host_mgr = P2pRoomManager::new(host_paths.clone());
    let guest_mgr = P2pRoomManager::new(guest_paths.clone());

    let rt_status = host_mgr
        .prepare_runtime(&host_db, &net, None)
        .await
        .expect("prepare EasyTier v2.7.2");
    assert!(rt_status.ready);
    let core_bin = PathBuf::from(rt_status.core_path.expect("core path"));

    let relay_listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let relay_port = relay_listener.local_addr().unwrap().port();
    drop(relay_listener);
    let relay_rpc_listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let relay_rpc_port = relay_rpc_listener.local_addr().unwrap().port();
    drop(relay_rpc_listener);

    let relay_lan_ip = core_p2p::lan::discover_local_ipv4_interfaces()
        .into_iter()
        .find(|ip| !ip.is_unspecified() && !ip.is_loopback())
        .expect("need a non-loopback local IPv4 for EasyTier relay test");

    let mut relay_cmd = tokio::process::Command::new(&core_bin);
    relay_cmd
        .arg("--no-tun")
        .arg("--network-name")
        .arg("morphcraft-live-relay")
        .arg("--network-secret")
        .arg("relay-secret")
        .arg("-l")
        .arg(format!("tcp://0.0.0.0:{relay_port}"))
        .arg("--rpc-portal")
        .arg(format!("127.0.0.1:{relay_rpc_port}"))
        .arg("--console-log-level")
        .arg("warn")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let mut relay_child = relay_cmd.spawn().expect("spawn local EasyTier relay");
    tokio::time::sleep(Duration::from_millis(600)).await;

    let peers = vec![format!("tcp://{relay_lan_ip}:{relay_port}")];
    let host_state = host_mgr
        .create_host_room_with_peers(
            &host_db,
            &net,
            CreateHostRoomReq {
                instance_id: Some(host_inst.id.clone()),
                share_environment: true,
                host_display_name: Some("LiveHost".to_string()),
                manual_port: Some(fake_mc_port),
            },
            peers.clone(),
            None,
        )
        .await
        .expect("create real host room");
    let room_code = host_state.room_code.clone().expect("room code");

    let _guest_state = guest_mgr
        .join_guest_room_with_peers(
            &guest_db,
            &net,
            &room_code,
            Some("LiveGuest".to_string()),
            peers,
            None,
        )
        .await
        .expect("join real guest room");

    let mut rx = guest_mgr.subscribe();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
    let ready_state = loop {
        let cur = rx.borrow().clone();
        if cur.phase == P2pRoomPhase::GuestReady && cur.guest_local_port.is_some() {
            break cur;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "Timed out waiting for real EasyTier Host+Guest handshake: {cur:?}"
        );
        let _ = tokio::time::timeout(Duration::from_secs(3), rx.changed()).await;
    };

    assert!(ready_state.peer_supports_sync);
    let local_port = ready_state.guest_local_port.unwrap();

    let mut tcp = TcpStream::connect((Ipv4Addr::LOCALHOST, local_port))
        .await
        .expect("connect guest local proxy");
    tcp.write_all(b"HELLO_REAL_EASYTIER").await.unwrap();
    let mut echo = vec![0u8; 27];
    tokio::time::timeout(Duration::from_secs(10), tcp.read_exact(&mut echo))
        .await
        .expect("echo timeout")
        .expect("echo read");
    assert_eq!(&echo, b"MC_ECHO:HELLO_REAL_EASYTIER");

    let preview = guest_mgr
        .preview_environment_sync(&guest_db, &net, None, None)
        .await
        .expect("live preview over EasyTier");
    assert_eq!(preview.host_instance_name, "LiveHostPack");
    assert_eq!(preview.total_files, 2);
    assert_eq!(preview.unverified_custom_jars.len(), 1);

    guest_mgr.leave_room().await;
    host_mgr.leave_room().await;
    let _ = relay_child.start_kill();
    let _ = relay_child.wait().await;
    mc_srv_task.abort();
}
