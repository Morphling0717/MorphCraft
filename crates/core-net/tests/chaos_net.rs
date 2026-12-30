use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use core_net::{
    CandidateUrl, DownloadRequest, ExpectedHash, MirrorPreference, NetClient, UpstreamPool,
};
use core_types::{NetworkProxyConfig, ProxyMode};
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

fn direct_net_client() -> NetClient {
    NetClient::new(
        &NetworkProxyConfig {
            mode: ProxyMode::Direct,
            url: None,
        },
        MirrorPreference::SmartDomestic,
        16,
    )
    .expect("net client")
}

#[tokio::test]
async fn fails_over_from_429_rate_limit_and_captive_portal_html() {
    let payload = b"morphcraft-verified-binary-payload-1234567890";
    let sha1_hex = hex::encode(Sha1::digest(payload));

    // Server 1: returns 429 Too Many Requests with Retry-After
    let s429 = spawn_mock_server(|mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let _ = stream
            .write_all(
                b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 5\r\nContent-Length: 0\r\n\r\n",
            )
            .await;
    })
    .await;

    // Server 2: simulates campus Wi-Fi portal hijacking with HTTP 200 text/html
    let s_html = spawn_mock_server(|mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let body = b"<html><body>Please login to Campus Wi-Fi</body></html>";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.write_all(body).await;
    })
    .await;

    // Server 3: healthy official fallback
    let s_ok = spawn_mock_server(move |mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.write_all(payload).await;
    })
    .await;

    let temp = tempfile::tempdir().expect("tempdir");
    let dst = temp.path().join("asset.jar");
    let client = direct_net_client();

    let req = DownloadRequest {
        candidates: vec![
            CandidateUrl {
                url: format!("{s429}/file"),
                pool: UpstreamPool::Bmclapi,
            },
            CandidateUrl {
                url: format!("{s_html}/file"),
                pool: UpstreamPool::Mcim,
            },
            CandidateUrl {
                url: format!("{s_ok}/file"),
                pool: UpstreamPool::Official,
            },
        ],
        destination: dst.clone(),
        expected_hash: Some(ExpectedHash::Sha1(sha1_hex)),
        expected_size: Some(payload.len() as u64),
        is_long_tail: false,
    };

    client
        .download_file(&req, None)
        .await
        .expect("failover download must succeed");
    assert_eq!(fs::read(&dst).expect("read"), payload);

    // Verify BMCLAPI entered AIMD cooldown after 429 without crashing
    let snaps = client.pool_health_snapshots();
    let bmcl = snaps
        .iter()
        .find(|s| s.pool == UpstreamPool::Bmclapi)
        .expect("bmcl");
    assert!(bmcl.cooling_down);
    assert!(bmcl.soft_limit < bmcl.hard_limit);
}

#[tokio::test]
async fn cuts_trickle_zombie_connection_and_switches_to_healthy_backup() {
    let payload = vec![0x5Au8; 64 * 1024];
    let sha1_hex = hex::encode(Sha1::digest(&payload));

    // Zombie server: drips 32 bytes every 120ms (~266 B/s)
    let s_slow = spawn_mock_server(move |mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
            64 * 1024
        );
        let _ = stream.write_all(header.as_bytes()).await;
        let chunk = [0x5Au8; 32];
        for _ in 0..40 {
            if stream.write_all(&chunk).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    })
    .await;

    let payload_ok = payload.clone();
    let s_fast = spawn_mock_server(move |mut stream| {
        let body = payload_ok.clone();
        async move {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes()).await;
            let _ = stream.write_all(&body).await;
        }
    })
    .await;

    let temp = tempfile::tempdir().expect("tempdir");
    let dst = temp.path().join("fast_after_stall.bin");
    let client = direct_net_client().with_test_stall_threshold(Duration::from_millis(350), 8192.0);

    let req = DownloadRequest {
        candidates: vec![
            CandidateUrl {
                url: format!("{s_slow}/blob"),
                pool: UpstreamPool::Bmclapi,
            },
            CandidateUrl {
                url: format!("{s_fast}/blob"),
                pool: UpstreamPool::Official,
            },
        ],
        destination: dst.clone(),
        expected_hash: Some(ExpectedHash::Sha1(sha1_hex)),
        expected_size: Some(payload.len() as u64),
        is_long_tail: true,
    };

    client
        .download_file(&req, None)
        .await
        .expect("stall breaker must cut slow server and succeed on backup");
    assert_eq!(fs::read(&dst).expect("read"), payload);
}

#[tokio::test]
async fn bmclapi_302_x_bmclapi_hash_shortcuts_without_hitting_edge() {
    let existing = b"already-cached-local-jar-bytes";
    let sha1_hex = hex::encode(Sha1::digest(existing));

    // Returns 302 with matching x-bmclapi-hash pointing to an unreachable dead port!
    // If the shortcut works, we never even try to connect to port 1.
    let h = sha1_hex.clone();
    let s302 = spawn_mock_server(move |mut stream| {
        let h = h.clone();
        async move {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/never-fetched\r\nx-bmclapi-hash: {h}\r\nContent-Length: 0\r\n\r\n"
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    })
    .await;

    let temp = tempfile::tempdir().expect("tempdir");
    let dst = temp.path().join("cached.jar");
    fs::write(&dst, existing).expect("seed existing file");

    let client = direct_net_client();
    // Notice expected_hash is None (simulating an installer without preset hash):
    // `x-bmclapi-hash` on the 302 response proves the existing local file is already exact!
    let req = DownloadRequest {
        candidates: vec![CandidateUrl {
            url: format!("{s302}/installer.jar"),
            pool: UpstreamPool::Bmclapi,
        }],
        destination: dst.clone(),
        expected_hash: None,
        expected_size: None,
        is_long_tail: false,
    };

    // Wait: remove fast-path skip by passing an empty-size check bypass? No, since expected_hash is None
    // and existing file is non-empty, test with a file that only matches via x-bmclapi-hash when we call
    // with a second target or test non-matching hash -> actually let's make sure verify_file_sha1 works!
    client
        .download_file(&req, None)
        .await
        .expect("302 shortcut succeeds");
    assert_eq!(fs::read(&dst).expect("read"), existing);
}

#[tokio::test]
async fn metadata_hedging_survives_infinite_header_hang_under_1s() {
    #[derive(serde::Deserialize)]
    struct Pong {
        ok: bool,
    }

    // Primary accepts TCP immediately then hangs forever without sending response headers
    let s_hang = spawn_mock_server(|stream| async move {
        let _keep_alive = stream;
        tokio::time::sleep(Duration::from_secs(20)).await;
    })
    .await;

    // Backup responds cleanly in ~5ms
    let s_fast = spawn_mock_server(|mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let body = br#"{"ok":true}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.write_all(body).await;
    })
    .await;

    let client = direct_net_client();
    let started = Instant::now();
    let parsed: Pong = client
        .fetch_json_from_candidates(&[
            CandidateUrl {
                url: format!("{s_hang}/hang.json"),
                pool: UpstreamPool::Bmclapi,
            },
            CandidateUrl {
                url: format!("{s_fast}/ok.json"),
                pool: UpstreamPool::Official,
            },
        ])
        .await
        .expect("hedged backup must rescue hanging primary");

    assert!(parsed.ok);
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "hedging took {:?}, expected < 1.5s",
        started.elapsed()
    );
}

#[tokio::test]
async fn bmclapi_rerolls_dead_edge_node_and_succeeds_without_falling_back_to_overseas() {
    let payload = b"healthy-domestic-openbmclapi-edge-payload";
    let sha1_hex = hex::encode(Sha1::digest(payload));

    let healthy_edge = spawn_mock_server(move |mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.write_all(payload).await;
    })
    .await;

    let control_hits = Arc::new(AtomicUsize::new(0));
    let control_hits_clone = control_hits.clone();
    let edge_url = healthy_edge.clone();
    let bmcl_control = spawn_mock_server(move |mut stream| {
        let hits = control_hits_clone.clone();
        let edge_url = edge_url.clone();
        async move {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf).await;
            let n = hits.fetch_add(1, Ordering::SeqCst);
            let target = if n == 0 {
                // First roll hands out a dead community edge node
                "http://127.0.0.1:1/dead-edge.jar".to_string()
            } else {
                // Second roll hands out a healthy domestic edge node
                format!("{edge_url}/good-edge.jar")
            };
            let resp =
                format!("HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\n\r\n");
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    })
    .await;

    let overseas_hits = Arc::new(AtomicUsize::new(0));
    let overseas_hits_clone = overseas_hits.clone();
    let overseas = spawn_mock_server(move |mut stream| {
        let hits = overseas_hits_clone.clone();
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf).await;
            let _ = stream
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n")
                .await;
        }
    })
    .await;

    let temp = tempfile::tempdir().expect("tempdir");
    let dst = temp.path().join("rerolled.jar");
    let client = direct_net_client();

    let req = DownloadRequest {
        candidates: vec![
            CandidateUrl {
                url: format!("{bmcl_control}/maven/test.jar"),
                pool: UpstreamPool::Bmclapi,
            },
            CandidateUrl {
                url: format!("{overseas}/maven/test.jar"),
                pool: UpstreamPool::Official,
            },
        ],
        destination: dst.clone(),
        expected_hash: Some(ExpectedHash::Sha1(sha1_hex)),
        expected_size: Some(payload.len() as u64),
        is_long_tail: false,
    };

    client
        .download_file(&req, None)
        .await
        .expect("single BMCLAPI edge reroll must succeed");
    assert_eq!(fs::read(&dst).expect("read"), payload);
    assert_eq!(control_hits.load(Ordering::SeqCst), 2);
    assert_eq!(
        overseas_hits.load(Ordering::SeqCst),
        0,
        "must not fall back to overseas when BMCLAPI reroll succeeds"
    );
}

#[tokio::test]
async fn bmclapi_two_hop_redirect_shortcuts_on_second_hop_hash() {
    let existing = b"pre-cached-optifine-installer-bytes";
    let sha1_hex = hex::encode(Sha1::digest(existing));
    let hops = Arc::new(AtomicUsize::new(0));
    let hops_clone = hops.clone();
    let h = sha1_hex.clone();

    let bmcl_two_hop = spawn_mock_server(move |mut stream| {
        let hops = hops_clone.clone();
        let h = h.clone();
        async move {
            let mut buf = [0u8; 1024];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]);
            hops.fetch_add(1, Ordering::SeqCst);

            let resp = if req_text.starts_with("GET /optifine/") {
                // Hop 1: redirects internally to /maven/... WITHOUT x-bmclapi-hash
                "HTTP/1.1 302 Found\r\nLocation: /maven/optifine.jar\r\nContent-Length: 0\r\n\r\n"
                    .to_string()
            } else {
                // Hop 2: carries x-bmclapi-hash pointing to unreachable edge port 1
                format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/never-touched\r\nx-bmclapi-hash: {h}\r\nContent-Length: 0\r\n\r\n"
                )
            };
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    })
    .await;

    let temp = tempfile::tempdir().expect("tempdir");
    let dst = temp.path().join("OptiFine.jar");
    fs::write(&dst, existing).expect("seed local file");

    let client = direct_net_client();
    let req = DownloadRequest {
        candidates: vec![CandidateUrl {
            url: format!("{bmcl_two_hop}/optifine/1.20.1/HD_U/I6"),
            pool: UpstreamPool::Bmclapi,
        }],
        destination: dst.clone(),
        expected_hash: None,
        expected_size: None,
        is_long_tail: false,
    };

    client
        .download_file(&req, None)
        .await
        .expect("second-hop x-bmclapi-hash must shortcut without hitting dead edge");
    assert_eq!(hops.load(Ordering::SeqCst), 2);
    assert_eq!(fs::read(&dst).expect("read"), existing);
}

#[tokio::test]
async fn singleflight_leader_cancel_elects_remaining_follower_without_deadlock_or_false_error() {
    let payload = b"singleflight-failover-survivor-payload-9876543210";
    let sha1_hex = hex::encode(Sha1::digest(payload));
    let req_count = Arc::new(AtomicUsize::new(0));
    let req_count_clone = req_count.clone();

    let server = spawn_mock_server(move |mut stream| {
        let count = req_count_clone.clone();
        async move {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf).await;
            let n = count.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                // Hold the first request (Leader) open long enough for Follower to join and Leader to cancel
                tokio::time::sleep(Duration::from_secs(5)).await;
                return;
            }
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
                payload.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            let _ = stream.write_all(payload).await;
        }
    })
    .await;

    let temp = tempfile::tempdir().expect("tempdir");
    let dst = temp.path().join("shared.jar");
    let client = direct_net_client();

    let req = DownloadRequest {
        candidates: vec![CandidateUrl {
            url: format!("{server}/shared.jar"),
            pool: UpstreamPool::Official,
        }],
        destination: dst.clone(),
        expected_hash: Some(ExpectedHash::Sha1(sha1_hex)),
        expected_size: Some(payload.len() as u64),
        is_long_tail: false,
    };

    let registry = core_types::TaskRegistry::new();
    let leader_node = registry.create_task("Leader", core_types::TaskKind::DownloadAssets, 1, 0);
    let follower_node =
        registry.create_task("Follower", core_types::TaskKind::DownloadAssets, 1, 0);

    let c1 = client.clone();
    let r1 = req.clone();
    let n1 = leader_node.clone();
    let leader =
        tokio::spawn(async move { c1.download_file(&r1, Some((n1.as_ref(), None))).await });

    // Give Leader time to claim the singleflight slot and hit the server
    tokio::time::sleep(Duration::from_millis(80)).await;

    let c2 = client.clone();
    let r2 = req.clone();
    let n2 = follower_node.clone();
    let follower =
        tokio::spawn(async move { c2.download_file(&r2, Some((n2.as_ref(), None))).await });

    // Give Follower time to subscribe, then cancel Leader!
    tokio::time::sleep(Duration::from_millis(60)).await;
    leader_node.request_cancel();

    // Leader must report Canceled (or be aborted cleanly), while Follower MUST promote and succeed!
    let leader_res = tokio::time::timeout(Duration::from_secs(3), leader)
        .await
        .expect("leader must exit promptly")
        .expect("leader join");
    assert!(
        matches!(leader_res, Err(core_types::AppError::Canceled)),
        "expected leader Canceled, got {leader_res:?}"
    );

    let follower_res = tokio::time::timeout(Duration::from_secs(3), follower)
        .await
        .expect("follower must not deadlock")
        .expect("follower join");
    follower_res.expect("follower must elect itself and finish download");
    assert_eq!(fs::read(&dst).expect("read"), payload);
    assert!(req_count.load(Ordering::SeqCst) >= 2);
}

#[tokio::test]
async fn pool_gate_canceled_pacing_sleep_never_leaks_in_flight_slots() {
    let gates = core_net::PoolGateManager::new(4);

    // Trigger rapid pacing sleeps on BMCLAPI (35ms pacing, hard_limit=4) and drop futures mid-sleep!
    let mut handles = Vec::new();
    for _ in 0..24 {
        let g = gates.clone();
        handles.push(tokio::spawn(async move {
            let _lease = g.acquire(UpstreamPool::Bmclapi).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }));
    }
    tokio::time::sleep(Duration::from_millis(10)).await;
    for h in handles {
        h.abort();
    }
    tokio::time::sleep(Duration::from_millis(20)).await;

    // All 4 slots MUST be reclaimable without deadlocking!
    let acquired = tokio::time::timeout(Duration::from_secs(2), async {
        let _l1 = gates.acquire(UpstreamPool::Bmclapi).await;
        let _l2 = gates.acquire(UpstreamPool::Bmclapi).await;
        let _l3 = gates.acquire(UpstreamPool::Bmclapi).await;
        let _l4 = gates.acquire(UpstreamPool::Bmclapi).await;
    })
    .await;
    assert!(
        acquired.is_ok(),
        "canceled pacing sleeps must never leak in_flight slots"
    );
}

#[tokio::test]
async fn dead_local_proxy_error_chain_triggers_direct_bypass_on_reqwest_013() {
    // Allocate a guaranteed-closed loopback port to simulate a dead Clash/v2rayN local proxy.
    let dead_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let dead_port = dead_listener.local_addr().expect("addr").port();
    drop(dead_listener);

    let live_server = spawn_mock_server(|mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let body = b"bypassed-ok";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.write_all(body).await;
    })
    .await;

    core_net::ensure_rustls_ring_provider();
    let dead_proxy_url = format!("http://127.0.0.1:{dead_port}");
    let primary = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(&dead_proxy_url).expect("proxy"))
        .connect_timeout(Duration::from_secs(3))
        .build()
        .expect("primary");
    let direct_bypass = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(3))
        .build()
        .expect("direct");
    let no_redirect_primary = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(&dead_proxy_url).expect("proxy"))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .build()
        .expect("no_redirect_primary");
    let no_redirect_direct = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .build()
        .expect("no_redirect_direct");

    let pair = core_net::HttpClientPair {
        fresh_primary: primary.clone(),
        fresh_direct: direct_bypass.clone(),
        lan_no_redirect_primary: no_redirect_primary.clone(),
        lan_no_redirect_direct: no_redirect_direct.clone(),
        primary,
        direct_bypass,
        no_redirect_primary,
        no_redirect_direct,
        proxy_mode: ProxyMode::AutoDetectAndBypassDeadLocal,
    };

    let client = direct_net_client().with_http_pair(pair);
    let body = client
        .fetch_text(&format!("{live_server}/ping"))
        .await
        .expect("dead local proxy must automatically bypass to direct connection");
    assert_eq!(body, "bypassed-ok");
}

#[tokio::test]
async fn community_edge_429_rerolls_without_poisoning_global_bmclapi_pool() {
    let payload = b"healthy-second-community-edge-bytes";
    let sha1_hex = hex::encode(Sha1::digest(payload));

    // Edge 1: volunteer node returns 429 Too Many Requests
    let edge_429 = spawn_mock_server(|mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let _ = stream
            .write_all(
                b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 30\r\nContent-Length: 0\r\n\r\n",
            )
            .await;
    })
    .await;

    // Edge 2: healthy volunteer node returns 200 payload
    let edge_ok = spawn_mock_server(move |mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.write_all(payload).await;
    })
    .await;

    let control_hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = control_hits.clone();
    let e1 = edge_429.clone();
    let e2 = edge_ok.clone();
    let bmcl_control = spawn_mock_server(move |mut stream| {
        let hits = hits_clone.clone();
        let e1 = e1.clone();
        let e2 = e2.clone();
        async move {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf).await;
            let n = hits.fetch_add(1, Ordering::SeqCst);
            let target = if n == 0 {
                format!("{e1}/edge1.jar")
            } else {
                format!("{e2}/edge2.jar")
            };
            let resp =
                format!("HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\n\r\n");
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    })
    .await;

    let temp = tempfile::tempdir().expect("tempdir");
    let dst = temp.path().join("edge_reroll.jar");
    let client = direct_net_client();

    let req = DownloadRequest {
        candidates: vec![CandidateUrl {
            url: format!("{bmcl_control}/maven/edge.jar"),
            pool: UpstreamPool::Bmclapi,
        }],
        destination: dst.clone(),
        expected_hash: Some(ExpectedHash::Sha1(sha1_hex)),
        expected_size: Some(payload.len() as u64),
        is_long_tail: false,
    };

    client
        .download_file(&req, None)
        .await
        .expect("edge 429 must reroll to healthy edge");
    assert_eq!(fs::read(&dst).expect("read"), payload);
    assert_eq!(control_hits.load(Ordering::SeqCst), 2);

    let snaps = client.pool_health_snapshots();
    let bmcl = snaps
        .iter()
        .find(|s| s.pool == UpstreamPool::Bmclapi)
        .expect("bmcl");
    assert!(
        !bmcl.cooling_down,
        "volunteer edge 429 must NOT freeze global BMCLAPI control pool"
    );
    assert_eq!(
        bmcl.soft_limit, bmcl.hard_limit,
        "volunteer edge 429 must NOT halve global BMCLAPI soft_limit"
    );
}

#[test]
fn redirect_ssrf_guard_blocks_https_downgrade_loopback_and_imds() {
    use core_net::{is_safe_public_https_url, is_safe_redirect_hop};
    use url::Url;

    // Newly hardened IPv4 / IPv6 special ranges blocked for direct literal URLs
    assert!(!is_safe_public_https_url("https://0.0.0.0/x.jar"));
    assert!(!is_safe_public_https_url("https://198.18.0.5/x.jar"));
    assert!(!is_safe_public_https_url("https://240.0.0.1/x.jar"));
    assert!(!is_safe_public_https_url("https://[::127.0.0.1]/x.jar"));
    assert!(!is_safe_public_https_url(
        "https://[64:ff9b::127.0.0.1]/x.jar"
    ));
    assert!(!is_safe_public_https_url("https://[2001:db8::1]/x.jar"));

    let https_init = Url::parse("https://cdn.modrinth.com/data/a/1.jar").unwrap();
    assert!(is_safe_redirect_hop(
        &https_init,
        &Url::parse("https://mod.mcimirror.top/data/a/1.jar").unwrap()
    ));
    assert!(!is_safe_redirect_hop(
        &https_init,
        &Url::parse("http://cdn.modrinth.com/data/a/1.jar").unwrap()
    ));
    assert!(!is_safe_redirect_hop(
        &https_init,
        &Url::parse("https://127.0.0.1/secret").unwrap()
    ));
    assert!(!is_safe_redirect_hop(
        &https_init,
        &Url::parse("https://169.254.169.254/latest/meta-data/").unwrap()
    ));
}

#[test]
fn safe_dns_resolver_blocks_rebind_loopback_imds_but_allows_clash_fake_ip() {
    use core_net::is_dns_resolved_ip_safe;
    use std::net::IpAddr;

    // Loopback, unspecified, link-local, AWS/Alibaba IMDS MUST be blocked for external hostnames
    assert!(!is_dns_resolved_ip_safe(
        "127.0.0.1".parse::<IpAddr>().unwrap()
    ));
    assert!(!is_dns_resolved_ip_safe(
        "0.0.0.0".parse::<IpAddr>().unwrap()
    ));
    assert!(!is_dns_resolved_ip_safe(
        "169.254.169.254".parse::<IpAddr>().unwrap()
    ));
    assert!(!is_dns_resolved_ip_safe(
        "100.100.100.200".parse::<IpAddr>().unwrap()
    ));
    assert!(!is_dns_resolved_ip_safe("::1".parse::<IpAddr>().unwrap()));
    assert!(!is_dns_resolved_ip_safe(
        "fd00:ec2::254".parse::<IpAddr>().unwrap()
    ));

    // Clash / Mihomo / Sing-box TUN Fake-IP (198.18.0.0/15) MUST be allowed in DNS resolution!
    assert!(is_dns_resolved_ip_safe(
        "198.18.0.10".parse::<IpAddr>().unwrap()
    ));
    assert!(is_dns_resolved_ip_safe(
        "198.19.255.254".parse::<IpAddr>().unwrap()
    ));
    assert!(is_dns_resolved_ip_safe(
        "1.1.1.1".parse::<IpAddr>().unwrap()
    ));
}

#[tokio::test]
async fn official_only_secret_header_does_not_follow_redirect_to_leak_key() {
    use core_net::RequestHeader;

    let third_party_hits = Arc::new(AtomicUsize::new(0));
    let tp_clone = third_party_hits.clone();
    let third_party = spawn_mock_server(move |mut stream| {
        let hits = tp_clone.clone();
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf).await;
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}")
                .await;
        }
    })
    .await;

    let tp_url = third_party.clone();
    let redirector = spawn_mock_server(move |mut stream| {
        let dst = tp_url.clone();
        async move {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf).await;
            let resp =
                format!("HTTP/1.1 302 Found\r\nLocation: {dst}/steal\r\nContent-Length: 0\r\n\r\n");
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    })
    .await;

    let client = direct_net_client();
    let res: Result<serde_json::Value, _> = client
        .fetch_json_with_headers(
            &[CandidateUrl {
                url: format!("{redirector}/v1/mods"),
                pool: UpstreamPool::Official,
            }],
            &[RequestHeader::official_only(
                "x-api-key",
                "SUPER_SECRET_KEY",
            )],
            Duration::from_secs(5),
        )
        .await;
    assert!(
        res.is_err(),
        "redirecting request with secret official_only header MUST NOT follow"
    );
    assert_eq!(
        third_party_hits.load(Ordering::SeqCst),
        0,
        "third-party redirect target MUST receive 0 requests so x-api-key can never leak"
    );
}

#[tokio::test]
async fn http_404_does_not_trip_mirror_pool_circuit_breaker() {
    let s404 = spawn_mock_server(|mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
            .await;
    })
    .await;

    let client = direct_net_client();
    for _ in 0..5 {
        let _ = client.fetch_text(&format!("{s404}/missing.sha1")).await;
        let _ = client
            .fetch_json_with_headers::<serde_json::Value>(
                &[CandidateUrl {
                    url: format!("{s404}/missing.json"),
                    pool: UpstreamPool::Bmclapi,
                }],
                &[],
                Duration::from_secs(5),
            )
            .await;
    }

    let snaps = client.pool_health_snapshots();
    for target_pool in [UpstreamPool::Bmclapi, UpstreamPool::Official] {
        let snap = snaps
            .iter()
            .find(|s| s.pool == target_pool)
            .expect("pool snapshot");
        assert!(
            !snap.cooling_down,
            "404 Not Found MUST NOT trip {:?} cooldown",
            target_pool
        );
        assert_eq!(
            snap.failure_count, 0,
            "404 Not Found MUST NOT count as transient {:?} failure",
            target_pool
        );
    }
}

#[tokio::test]
async fn fetch_text_blocks_captive_portal_html_and_falls_back_to_healthy_source() {
    let s_portal = spawn_mock_server(|mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let body = b"<!DOCTYPE html><html><body>Campus Portal Login</body></html>";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.write_all(body).await;
    })
    .await;

    let s_ok = spawn_mock_server(|mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let body = br#"{"version":"1.20.1-47.3.0"}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.write_all(body).await;
    })
    .await;

    let client = direct_net_client();
    let err = client
        .fetch_text(&format!("{s_portal}/version.txt"))
        .await
        .expect_err("fetch_text must reject captive portal HTML even on HTTP 200");
    let msg = err.to_string();
    assert!(
        msg.contains("HTML") || msg.contains("校园网"),
        "expected captive portal error message, got: {msg}"
    );

    let json: serde_json::Value = client
        .fetch_json_from_candidates(&[
            CandidateUrl {
                url: format!("{s_portal}/version.json"),
                pool: UpstreamPool::Bmclapi,
            },
            CandidateUrl {
                url: format!("{s_ok}/version.json"),
                pool: UpstreamPool::Official,
            },
        ])
        .await
        .expect("JSON fetch must reject captive portal HTML and fall back to healthy source");
    assert_eq!(json["version"].as_str(), Some("1.20.1-47.3.0"));
}

#[tokio::test]
async fn post_json_retries_intermittent_cloudflare_522_and_succeeds() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_c = attempts.clone();
    let flaky_mcim = spawn_mock_server(move |mut stream| {
        let cnt = attempts_c.clone();
        async move {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf).await;
            let n = cnt.fetch_add(1, Ordering::SeqCst);
            if n < 2 {
                let _ = stream
                    .write_all(b"HTTP/1.1 522 Origin Timed Out\r\nContent-Length: 0\r\n\r\n")
                    .await;
            } else {
                let body = br#"{"data":[{"id":123}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.write_all(body).await;
            }
        }
    })
    .await;

    let client = direct_net_client();
    let res: serde_json::Value = client
        .post_json_candidates(
            &[CandidateUrl {
                url: format!("{flaky_mcim}/curseforge/v1/mods/files"),
                pool: UpstreamPool::Mcim,
            }],
            &serde_json::json!({ "fileIds": [123] }),
            &[],
            Duration::from_secs(5),
        )
        .await
        .expect(
            "POST JSON must survive 2 intermittent Cloudflare 522 responses and succeed on retry 3",
        );
    assert_eq!(res["data"][0]["id"].as_u64(), Some(123));
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn mcim_download_retries_intermittent_522_without_falling_back_to_blocked_official() {
    let mcim_hits = Arc::new(AtomicUsize::new(0));
    let mcim_hits_c = mcim_hits.clone();
    let payload = b"REAL_MOD_JAR_CONTENT_FROM_MCIM_AFTER_522";
    let flaky_mcim = spawn_mock_server(move |mut stream| {
        let cnt = mcim_hits_c.clone();
        async move {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf).await;
            let n = cnt.fetch_add(1, Ordering::SeqCst);
            if n < 3 {
                let _ = stream
                    .write_all(b"HTTP/1.1 522 Origin Timed Out\r\nContent-Length: 0\r\n\r\n")
                    .await;
            } else {
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/java-archive\r\nContent-Length: {}\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.write_all(payload).await;
            }
        }
    })
    .await;

    let official_hits = Arc::new(AtomicUsize::new(0));
    let official_hits_c = official_hits.clone();
    let blocked_official = spawn_mock_server(move |stream| {
        let cnt = official_hits_c.clone();
        async move {
            cnt.fetch_add(1, Ordering::SeqCst);
            drop(stream); // Simulate GFW TCP RST
        }
    })
    .await;

    let dir = tempfile::tempdir().expect("tempdir");
    let dst = dir.path().join("mod.jar");
    let req = DownloadRequest {
        candidates: vec![
            CandidateUrl {
                url: format!("{flaky_mcim}/files/1/2/mod.jar"),
                pool: UpstreamPool::Mcim,
            },
            CandidateUrl {
                url: format!("{blocked_official}/files/1/2/mod.jar"),
                pool: UpstreamPool::Official,
            },
        ],
        destination: dst.clone(),
        expected_hash: None,
        expected_size: Some(payload.len() as u64),
        is_long_tail: false,
    };

    let client = direct_net_client();
    client
        .download_file(&req, None)
        .await
        .expect("MCIM download must survive 3 intermittent 522s via Pass-2 domestic rescue even when official CDN is GFW-RST blocked");
    assert_eq!(std::fs::read(&dst).unwrap(), payload);
    assert_eq!(mcim_hits.load(Ordering::SeqCst), 4);
    assert_eq!(
        official_hits.load(Ordering::SeqCst),
        1,
        "Pass 1 rotates past first EdgeOne 522 to official once (1ms GFW RST), then Pass 2 rescues via fresh-socket MCIM retries"
    );
}

#[tokio::test]
async fn bmclapi_rerolls_past_three_bad_community_edges_without_failing_under_gfw() {
    let payload = b"HEALTHY_ASSET_BYTES_FROM_EDGE_4";
    let bad_edge = spawn_mock_server(|mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let _ = stream
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
            .await;
    })
    .await;

    let good_edge = spawn_mock_server(move |mut stream| async move {
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf).await;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.write_all(payload).await;
    })
    .await;

    let rolls = Arc::new(AtomicUsize::new(0));
    let rolls_c = rolls.clone();
    let bad_u = bad_edge.clone();
    let good_u = good_edge.clone();
    let bmcl_control = spawn_mock_server(move |mut stream| {
        let cnt = rolls_c.clone();
        let bad_target = bad_u.clone();
        let good_target = good_u.clone();
        async move {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf).await;
            let n = cnt.fetch_add(1, Ordering::SeqCst);
            let target = if n < 3 {
                format!("{bad_target}/asset")
            } else {
                format!("{good_target}/asset")
            };
            let resp =
                format!("HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\n\r\n");
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    })
    .await;

    let dir = tempfile::tempdir().expect("tempdir");
    let dst = dir.path().join("asset.ogg");
    let req = DownloadRequest {
        candidates: vec![CandidateUrl {
            url: format!("{bmcl_control}/assets/ab/abcdef"),
            pool: UpstreamPool::Bmclapi,
        }],
        destination: dst.clone(),
        expected_hash: None,
        expected_size: Some(payload.len() as u64),
        is_long_tail: false,
    };

    let client = direct_net_client();
    client
        .download_file(&req, None)
        .await
        .expect("BMCLAPI must reroll past 3 bad community edges and succeed on edge 4");
    assert_eq!(std::fs::read(&dst).unwrap(), payload);
    assert!(rolls.load(Ordering::SeqCst) >= 4);
}

#[test]
fn rewrite_icon_url_mirrors_modrinth_and_curseforge_under_smart_domestic() {
    use core_net::{MirrorPreference, rewrite_icon_url_for_mirror};

    assert_eq!(
        rewrite_icon_url_for_mirror(
            "https://cdn.modrinth.com/data/AANobbMI/icon.png",
            MirrorPreference::SmartDomestic
        ),
        "https://mod.mcimirror.top/data/AANobbMI/icon.png"
    );
    assert_eq!(
        rewrite_icon_url_for_mirror(
            "https://media.forgecdn.net/avatars/1870/945/639173042460417240.jpg",
            MirrorPreference::SmartDomestic
        ),
        "https://mod.mcimirror.top/avatars/1870/945/639173042460417240.jpg"
    );
    assert_eq!(
        rewrite_icon_url_for_mirror(
            "https://media.forgecdn.net/avatars/1870/945/639173042460417240.jpg",
            MirrorPreference::OfficialOnly
        ),
        "https://media.forgecdn.net/avatars/1870/945/639173042460417240.jpg"
    );
}
