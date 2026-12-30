use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use core_net::{CandidateUrl, DownloadRequest, MirrorPreference, NetClient, UpstreamPool};
use core_types::{NetworkProxyConfig, ProxyMode, TaskKind, TaskRegistry};
use sha1::{Digest as _, Sha1};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_mock_server<F, Fut>(handler: F) -> String
where
    F: Fn(tokio::net::TcpStream) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(handler(stream));
        }
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn x_bmclapi_hash_on_control_302_rejects_tampered_volunteer_edge_and_rolls_back_progress_bytes()
 {
    // Make payload > 64 KiB so StreamByteAccumulator flushes mid-stream to TaskNode before failing!
    let good_payload = vec![0x42u8; 96 * 1024];
    let mut tampered_payload = good_payload.clone();
    tampered_payload[90_000] ^= 0xFF;

    let expected_sha1 = hex::encode(Sha1::digest(&good_payload));

    let bad_edge_payload = tampered_payload.clone();
    let bad_edge = spawn_mock_server(move |mut stream| {
        let body = bad_edge_payload.clone();
        async move {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/java-archive\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes()).await;
            let _ = stream.write_all(&body).await;
        }
    })
    .await;

    let good_edge_payload = good_payload.clone();
    let good_edge = spawn_mock_server(move |mut stream| {
        let body = good_edge_payload.clone();
        async move {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/java-archive\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes()).await;
            let _ = stream.write_all(&body).await;
        }
    })
    .await;

    let hits = Arc::new(AtomicUsize::new(0));
    let hits_c = hits.clone();
    let sha1_hdr = expected_sha1.clone();
    let bad_u = bad_edge.clone();
    let good_u = good_edge.clone();
    let bmcl_control = spawn_mock_server(move |mut stream| {
        let hits = hits_c.clone();
        let h = sha1_hdr.clone();
        let b = bad_u.clone();
        let g = good_u.clone();
        async move {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf).await;
            let idx = hits.fetch_add(1, Ordering::SeqCst);
            let loc = if idx == 0 {
                format!("{b}/optifine.jar")
            } else {
                format!("{g}/optifine.jar")
            };
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nx-bmclapi-hash: {h}\r\nContent-Length: 0\r\n\r\n"
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    })
    .await;

    let temp = tempfile::tempdir().expect("tempdir");
    let dst = temp.path().join("OptiFine_installer.jar");
    let client = NetClient::new(
        &NetworkProxyConfig {
            mode: ProxyMode::Direct,
            url: None,
        },
        MirrorPreference::SmartDomestic,
        16,
    )
    .expect("client");

    let registry = TaskRegistry::new();
    let node = registry.create_task(
        "Download OptiFine",
        TaskKind::InstallLoader,
        1,
        good_payload.len() as u64,
    );

    // Note: expected_hash is None (simulating Forge / OptiFine installer download),
    // so stream verification MUST come from control-plane `x-bmclapi-hash` binding!
    let req = DownloadRequest {
        candidates: vec![CandidateUrl {
            url: format!("{bmcl_control}/optifine/1.20.1/HD_U/I6"),
            pool: UpstreamPool::Bmclapi,
        }],
        destination: dst.clone(),
        expected_hash: None,
        expected_size: None,
        is_long_tail: true,
    };

    client
        .download_file(&req, Some((&node, None)))
        .await
        .expect("must reject tampered volunteer edge 1 and succeed on volunteer edge 2");

    assert_eq!(hits.load(Ordering::SeqCst), 2);
    assert_eq!(fs::read(&dst).expect("read"), good_payload);

    let snap = node.snapshot(false);
    assert_eq!(
        snap.completed_bytes.get(),
        good_payload.len() as u64,
        "failed first attempt bytes must be rolled back so progress never exceeds 100%"
    );
}
