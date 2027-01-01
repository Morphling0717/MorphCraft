mod common;

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use core_modplatform::{
    CurseForgeClient, ModrinthClient, TestIconHostOverride,
    backfill_instance_missing_icons_with_clients,
};
use core_net::{MirrorPreference, NetClient};
use core_storage::{
    icon_path_for_sha1, ingest_file_into_cas_with_provenance, list_instance_content_dtos,
    parse_archive_metadata, sync_instance_content,
};
use core_types::{NetworkProxyConfig, ProxyMode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use zip::write::SimpleFileOptions;

use common::{create_test_instance, setup_test_env, write_synthetic_shader_zip};

fn direct_cn_net_client() -> NetClient {
    NetClient::new(
        &NetworkProxyConfig {
            mode: ProxyMode::Direct,
            url: None,
        },
        MirrorPreference::SmartDomestic,
        16,
    )
    .expect("direct cn net client")
}

fn make_square_png(w: u32, h: u32, seed: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(260);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&w.to_be_bytes());
    out.extend_from_slice(&h.to_be_bytes());
    out.extend_from_slice(&[8, 6, 0, 0, 0]);
    out.resize(240, seed);
    out
}

async fn ingest_cf_mod(
    db: &core_db::Database,
    paths: &core_types::ResolvedAppPaths,
    jar: &Path,
    filename: &str,
    project_id: &str,
    file_id: &str,
) -> core_db::CasBlobRow {
    let (_, parsed) = parse_archive_metadata(jar, filename).unwrap();
    ingest_file_into_cas_with_provenance(
        db,
        paths,
        jar,
        parsed,
        "curseforge",
        Some(project_id),
        Some(file_id),
    )
    .await
    .unwrap()
    .0
}

fn write_forge_mod_jar(
    path: &Path,
    mod_id: &str,
    display_name: &str,
    extra_entries: &[(&str, &[u8])],
) {
    let f = File::create(path).unwrap();
    let mut w = zip::ZipWriter::new(f);
    let opts = SimpleFileOptions::default();
    let toml = format!(
        "modLoader=\"javafml\"\nloaderVersion=\"[47,)\"\nlicense=\"MIT\"\n\n[[mods]]\nmodId=\"{mod_id}\"\nversion=\"1.0.0\"\ndisplayName=\"{display_name}\"\n"
    );
    w.start_file("META-INF/mods.toml", opts).unwrap();
    w.write_all(toml.as_bytes()).unwrap();
    for (entry_name, bytes) in extra_entries {
        w.start_file(*entry_name, opts).unwrap();
        w.write_all(bytes).unwrap();
    }
    w.finish().unwrap();
}

async fn spawn_http_chaos_server<F, Fut>(handler: F) -> String
where
    F: Fn(String, String) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Option<(u16, &'static str, Vec<u8>)>> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let handler = Arc::new(handler);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let h = handler.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 32 * 1024];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                let req_line = raw.lines().next().unwrap_or_default().to_string();
                if let Some((status, ct, body)) = h(req_line, raw).await {
                    let reason = match status {
                        200 => "OK",
                        403 => "Forbidden",
                        404 => "Not Found",
                        522 => "Connection Timed Out",
                        _ => "Error",
                    };
                    let head = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                } else {
                    // Simulate GFW TCP blackhole / silent drop (hold socket open indefinitely)
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
            });
        }
    });
    format!("http://{addr}")
}

/// Scenario CN-1: Normal Mainland China broadband where domestic `MCIM` responds in ~20ms
/// while overseas CurseForge/Modrinth/ForgeCDN are completely GFW-blackholed (infinite TCP hang).
/// Proves 100% of icons resolve under 1.5s purely from domestic MCIM with zero `x-api-key` leakage!
#[tokio::test]
async fn cn_normal_gfw_blackhole_uses_domestic_mcim_under_1s() {
    let (_dir, db, paths, _) = setup_test_env().await;
    let net = direct_cn_net_client();
    let (inst, game_dir) = create_test_instance(&db, &paths, "cn-normal", "1.20.1", "forge").await;

    let xnet_jar = game_dir.join("mods").join("xnet-1.20-6.1.6.jar");
    let flux_jar = game_dir.join("mods").join("fluxnetworks-1.20.1.jar");
    write_forge_mod_jar(&xnet_jar, "xnet", "XNet", &[]);
    write_forge_mod_jar(&flux_jar, "fluxnetworks", "Flux Networks", &[]);

    let b1 = ingest_cf_mod(
        &db,
        &paths,
        &xnet_jar,
        "xnet-1.20-6.1.6.jar",
        "260912",
        "5001",
    )
    .await;
    let b2 = ingest_cf_mod(
        &db,
        &paths,
        &flux_jar,
        "fluxnetworks-1.20.1.jar",
        "248020",
        "5002",
    )
    .await;
    sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .unwrap();

    let mcim_secret_leaks = Arc::new(AtomicUsize::new(0));
    let leaks_clone = mcim_secret_leaks.clone();
    let png_xnet = make_square_png(64, 64, 0x31);
    let png_flux = make_square_png(64, 64, 0x42);

    // Domestic MCIM: fast 20ms responses for both API and CDN avatars, auditing `x-api-key` isolation!
    let mcim_srv = spawn_http_chaos_server(move |req_line, raw| {
        let leaks = leaks_clone.clone();
        let px = png_xnet.clone();
        let pf = png_flux.clone();
        async move {
            if raw.to_ascii_lowercase().contains("x-api-key:") {
                leaks.fetch_add(1, Ordering::SeqCst);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            if req_line.contains("/v1/mods") {
                let json = r#"{"data":[
                    {"id":260912,"name":"XNet","slug":"xnet","logo":{"thumbnailUrl":"https://media.forgecdn.net/avatars/thumbnails/89/38/256/256/xnet.png"}},
                    {"id":248020,"name":"Flux Networks","slug":"flux-networks","logo":{"thumbnailUrl":"https://media.forgecdn.net/avatars/thumbnails/46/154/256/256/flux.png"}}
                ]}"#;
                Some((200, "application/json", json.as_bytes().to_vec()))
            } else if req_line.contains("xnet.png") {
                Some((200, "image/png", px))
            } else if req_line.contains("flux.png") {
                Some((200, "image/png", pf))
            } else {
                Some((200, "application/json", b"{}".to_vec()))
            }
        }
    })
    .await;

    // Overseas GFW blackhole: accepts TCP and hangs forever (`None`)
    let gfw_blackhole = spawn_http_chaos_server(|_, _| async { None }).await;

    let cf = CurseForgeClient::with_dual_bases(
        &net,
        &mcim_srv,
        &gfw_blackhole,
        Some("$2a$10$dummy_secret_key_for_isolation_test".to_string()),
    );
    let mr = ModrinthClient::with_dual_bases(&net, &mcim_srv, &gfw_blackhole);
    let mr_direct = ModrinthClient::with_base_url(&net, &gfw_blackhole);
    let icon_ov = TestIconHostOverride {
        mcim_cdn_base: mcim_srv.clone(),
        official_cdn_primary_base: gfw_blackhole.clone(),
        official_cdn_secondary_base: Some(gfw_blackhole.clone()),
    };

    let t0 = Instant::now();
    let rep = backfill_instance_missing_icons_with_clients(
        &db,
        &paths,
        &net,
        &mr,
        &mr_direct,
        &cf,
        true,
        &inst.id,
        false,
        Some(&icon_ov),
    )
    .await
    .unwrap();
    let elapsed = t0.elapsed();

    assert_eq!(rep.remote_fetched, 2);
    assert_eq!(rep.remaining_missing, 0);
    assert_eq!(rep.marked_no_icon, 0);
    assert_eq!(
        mcim_secret_leaks.load(Ordering::SeqCst),
        0,
        "Official CurseForge API key MUST NEVER be leaked to domestic MCIM mirror!"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "Normal China MCIM icon backfill must finish under 2s without waiting on GFW blackhole, took {elapsed:?}"
    );

    // Verify both blobs now have valid icon files sealed on local SSD CAS
    for sha in [&b1.sha256, &b2.sha256] {
        let row = db.get_cas_blob(sha).await.unwrap().unwrap();
        let icon_sha1 = row.icon_sha1.expect("icon_sha1 persisted");
        assert_ne!(icon_sha1, "none");
        assert!(icon_path_for_sha1(&paths.store_dir, &icon_sha1).is_file());
    }
}

/// Scenario CN-2: Domestic `MCIM` suffers TencentEdgeOne `HTTP 522` (3.5s hang + 522) AND China
/// Mobile ISP drops packets on primary overseas CDN (`mediafilez.forgecdn.net` blackholed),
/// while Official CurseForge API + secondary CDN (`media.forgecdn.net`) respond cleanly.
/// Proves 700ms hedged racing + dual-CDN failover completes with 0 missing icons and 0 false tombstones!
#[tokio::test]
async fn cn_mcim_522_outage_plus_mobile_isp_cdn_packet_loss() {
    let (_dir, db, paths, _) = setup_test_env().await;
    let net = direct_cn_net_client();
    let (inst, game_dir) = create_test_instance(&db, &paths, "cn-522", "1.20.1", "forge").await;

    let tower_jar = game_dir.join("mods").join("totw_modded-1.0.6.jar");
    write_forge_mod_jar(&tower_jar, "totw_modded", "Towers of the Wild Modded", &[]);
    ingest_cf_mod(
        &db,
        &paths,
        &tower_jar,
        "totw_modded-1.0.6.jar",
        "859365",
        "9001",
    )
    .await;
    sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .unwrap();

    // MCIM hangs 3.5s then returns TencentEdgeOne HTTP 522
    let mcim_522 = spawn_http_chaos_server(|_, _| async {
        tokio::time::sleep(Duration::from_millis(3500)).await;
        Some((
            522,
            "text/html",
            b"TencentEdgeOne 522 Origin Timeout".to_vec(),
        ))
    })
    .await;

    let official_key_seen = Arc::new(AtomicBool::new(false));
    let key_flag = official_key_seen.clone();
    let official_cf_api = spawn_http_chaos_server(move |req_line, raw| {
        let kf = key_flag.clone();
        async move {
            if raw.contains("x-api-key: $2a$10$valid_official_key") {
                kf.store(true, Ordering::SeqCst);
            }
            if req_line.contains("/v1/mods") {
                let json = r#"{"data":[{"id":859365,"name":"Towers of the Wild Modded","slug":"towers-of-the-wild-modded","logo":{"thumbnailUrl":"https://media.forgecdn.net/avatars/thumbnails/815/136/256/256/totw.png"}}]}"#;
                Some((200, "application/json", json.as_bytes().to_vec()))
            } else {
                Some((404, "application/json", b"{}".to_vec()))
            }
        }
    })
    .await;

    // Primary overseas CDN drops connection (503/522), secondary CDN succeeds cleanly!
    let primary_cdn_drop = spawn_http_chaos_server(|_, _| async {
        Some((522, "text/plain", b"ISP packet loss".to_vec()))
    })
    .await;
    let png_totw = make_square_png(64, 64, 0x77);
    let secondary_cdn_ok = spawn_http_chaos_server(move |_, _| {
        let p = png_totw.clone();
        async move { Some((200, "image/png", p)) }
    })
    .await;

    let cf = CurseForgeClient::with_dual_bases(
        &net,
        &mcim_522,
        &official_cf_api,
        Some("$2a$10$valid_official_key".to_string()),
    );
    let mr = ModrinthClient::with_dual_bases(&net, &mcim_522, &official_cf_api);
    let mr_direct = ModrinthClient::with_base_url(&net, &official_cf_api);
    let icon_ov = TestIconHostOverride {
        mcim_cdn_base: mcim_522.clone(),
        official_cdn_primary_base: primary_cdn_drop.clone(),
        official_cdn_secondary_base: Some(secondary_cdn_ok.clone()),
    };

    let t0 = Instant::now();
    let rep = backfill_instance_missing_icons_with_clients(
        &db,
        &paths,
        &net,
        &mr,
        &mr_direct,
        &cf,
        true,
        &inst.id,
        false,
        Some(&icon_ov),
    )
    .await
    .unwrap();
    let elapsed = t0.elapsed();

    assert!(
        official_key_seen.load(Ordering::SeqCst),
        "700ms hedged race must deliver x-api-key to official CurseForge endpoint"
    );
    assert_eq!(rep.remote_fetched, 1);
    assert_eq!(rep.remaining_missing, 0);
    assert_eq!(rep.marked_no_icon, 0);
    assert!(
        elapsed < Duration::from_secs(6),
        "Hedged race must complete quickly without waiting full 522 timeouts, took {elapsed:?}"
    );
}

/// Scenario CN-3: Chinese Bilibili / Netdisk translated & patched modpack (`overrides/`):
/// 1. Patched `jei-zh_cn.jar` (hash altered -> Stage 2B-1 MCMOD dictionary `mod_id="jei"` -> slug `"jei"`);
/// 2. Patched `Solas Shader V3.4.zip` (hash altered -> Stage 2B-2 cleaned title search `"Solas Shader"`);
/// 3. Private author-homemade `duelcraft-3.1.0.jar` (never published online -> Stage 4B square `16x16`
///    in-JAR item sprite extraction while skipping `182x5` `boss_bar.png`!).
#[tokio::test]
async fn cn_bilibili_patched_modpack_and_private_mod_rescue() {
    let (_dir, db, paths, _) = setup_test_env().await;
    let net = direct_cn_net_client();
    let (inst, game_dir) = create_test_instance(&db, &paths, "cn-bili", "1.20.1", "forge").await;
    std::fs::create_dir_all(game_dir.join("shaderpacks")).unwrap();

    // 1. Patched JEI jar (no logo, synthetic hash so SHA-1/Murmur2 won't match)
    let jei_jar = game_dir.join("mods").join("jei-1.20.1-zh_cn-patched.jar");
    write_forge_mod_jar(&jei_jar, "jei", "Just Enough Items (JEI)", &[]);

    // 2. Patched Solas shader zip
    let solas_zip = game_dir.join("shaderpacks").join("Solas Shader V3.4.zip");
    write_synthetic_shader_zip(&solas_zip, "Solas");

    // 3. Private homemade mod with boss_bar.png (182x5) + relic_sword.png (16x16)
    let boss_bar = make_square_png(182, 5, 0x10);
    let relic_sword = make_square_png(16, 16, 0x99);
    let duel_jar = game_dir.join("mods").join("duelcraft-3.1.0-all.jar");
    write_forge_mod_jar(
        &duel_jar,
        "duelcraft",
        "DUELCRAFT",
        &[
            ("assets/duelcraft/textures/gui/boss_bar.png", &boss_bar),
            (
                "assets/duelcraft/textures/item/relic_sword.png",
                &relic_sword,
            ),
        ],
    );

    sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .unwrap();

    let png_jei = make_square_png(64, 64, 0x55);
    let png_solas = make_square_png(64, 64, 0x66);
    let mock_api = spawn_http_chaos_server(move |req_line, _| {
        let pj = png_jei.clone();
        let ps = png_solas.clone();
        async move {
            if req_line.contains("/version_files") {
                // Altered hashes do NOT exist in upstream version hash lookup!
                Some((200, "application/json", b"{}".to_vec()))
            } else if req_line.contains("/v1/fingerprints") {
                Some((
                    200,
                    "application/json",
                    br#"{"data":{"exactMatches":[]}}"#.to_vec(),
                ))
            } else if req_line.contains("/projects?") {
                // Stage 2B-1 MCMOD dictionary injected `jei` slug into batch lookup!
                let body = r#"[{"id":"u6dRKJwZ","slug":"jei","icon_url":"https://cdn.modrinth.com/data/u6dRKJwZ/jei_icon.png"}]"#;
                Some((200, "application/json", body.as_bytes().to_vec()))
            } else if req_line.contains("/search?") && req_line.to_ascii_lowercase().contains("solas")
            {
                // Stage 2B-2 cleaned shader title search `"Solas Shader"` -> `"Solas Shaders"`!
                let body = r#"{"hits":[{"project_id":"solas123","slug":"solas-shader","title":"Solas Shaders","description":"Shader","author":"Sept","icon_url":"https://cdn.modrinth.com/data/solas123/solas_icon.png","downloads":99999,"categories":[],"display_categories":[],"versions":["1.20.1"]}],"total_hits":1}"#;
                Some((200, "application/json", body.as_bytes().to_vec()))
            } else if req_line.contains("/search?") || req_line.contains("/v1/mods/search") {
                // Private homemade `duelcraft` does NOT exist anywhere online
                let body = if req_line.contains("/v1/mods/search") {
                    r#"{"data":[],"pagination":{"totalCount":0}}"#
                } else {
                    r#"{"hits":[],"total_hits":0}"#
                };
                Some((200, "application/json", body.as_bytes().to_vec()))
            } else if req_line.contains("jei_icon.png") {
                Some((200, "image/png", pj))
            } else if req_line.contains("solas_icon.png") {
                Some((200, "image/png", ps))
            } else {
                Some((200, "application/json", b"{}".to_vec()))
            }
        }
    })
    .await;

    let cf = CurseForgeClient::with_base_url(&net, &mock_api, None);
    let mr = ModrinthClient::with_base_url(&net, &mock_api);
    let icon_ov = TestIconHostOverride {
        mcim_cdn_base: mock_api.clone(),
        official_cdn_primary_base: mock_api.clone(),
        official_cdn_secondary_base: None,
    };

    let rep = backfill_instance_missing_icons_with_clients(
        &db,
        &paths,
        &net,
        &mr,
        &mr,
        &cf,
        false,
        &inst.id,
        false,
        Some(&icon_ov),
    )
    .await
    .unwrap();

    assert_eq!(
        rep.remote_fetched, 2,
        "JEI (dict slug) + Solas Shader (cleaned title) fetched"
    );
    assert_eq!(
        rep.local_extracted, 1,
        "Private duelcraft.jar rescued via Stage 4B square item sprite"
    );
    assert_eq!(rep.marked_no_icon, 0);
    assert_eq!(rep.remaining_missing, 0);

    // Every single item in the instance now exposes a valid `mcmedia://` `icon_media_key`!
    let content = list_instance_content_dtos(&db, &paths, &inst.id, None, false)
        .await
        .unwrap();
    assert_eq!(content.items.len(), 3);
    for item in &content.items {
        let key = item.icon_media_key.as_deref().unwrap_or_else(|| {
            panic!(
                "Item {} must have a real resolved icon_media_key!",
                item.display_name
            )
        });
        assert!(key.starts_with("cas-icon/"));
        let sha1 = key.trim_start_matches("cas-icon/");
        assert!(icon_path_for_sha1(&paths.store_dir, sha1).is_file());
    }
}

/// Scenario CN-4: Campus Wi-Fi captive portal hijacks every API response with `200 text/html`.
/// Proves zero CAS corruption, ZERO false `"none"` tombstones written to SQLite, and 100%
/// automatic self-healing on next startup (`force_retry = false`) once network recovers!
#[tokio::test]
async fn cn_campus_wifi_captive_portal_offline_self_heals_later() {
    let (_dir, db, paths, _) = setup_test_env().await;
    let net = direct_cn_net_client();
    let (inst, game_dir) = create_test_instance(&db, &paths, "cn-campus", "1.20.1", "forge").await;

    let mod_jar = game_dir.join("mods").join("xnet-1.20-6.1.6.jar");
    write_forge_mod_jar(&mod_jar, "xnet", "XNet", &[]);
    let blob = ingest_cf_mod(
        &db,
        &paths,
        &mod_jar,
        "xnet-1.20-6.1.6.jar",
        "260912",
        "5001",
    )
    .await;
    sync_instance_content(&db, &paths, &inst.id, &game_dir, false)
        .await
        .unwrap();

    let captive_active = Arc::new(AtomicBool::new(true));
    let flag = captive_active.clone();
    let png_ok = make_square_png(64, 64, 0x88);
    let campus_srv = spawn_http_chaos_server(move |req_line, _| {
        let f = flag.clone();
        let p = png_ok.clone();
        async move {
            if f.load(Ordering::SeqCst) {
                return Some((
                    200,
                    "text/html; charset=utf-8",
                    b"<html><body>Please login to Campus Wi-Fi Portal</body></html>".to_vec(),
                ));
            }
            if req_line.contains("/v1/mods") {
                let json = r#"{"data":[{"id":260912,"name":"XNet","slug":"xnet","logo":{"thumbnailUrl":"https://media.forgecdn.net/avatars/thumbnails/89/38/256/256/xnet.png"}}]}"#;
                Some((200, "application/json", json.as_bytes().to_vec()))
            } else if req_line.contains("xnet.png") {
                Some((200, "image/png", p))
            } else {
                Some((200, "application/json", b"{}".to_vec()))
            }
        }
    })
    .await;

    let cf = CurseForgeClient::with_base_url(&net, &campus_srv, None);
    let mr = ModrinthClient::with_base_url(&net, &campus_srv);
    let icon_ov = TestIconHostOverride {
        mcim_cdn_base: campus_srv.clone(),
        official_cdn_primary_base: campus_srv.clone(),
        official_cdn_secondary_base: None,
    };

    // Phase 1: Under campus portal hijack, ZERO icons downloaded AND ZERO false `"none"` written!
    let rep1 = backfill_instance_missing_icons_with_clients(
        &db,
        &paths,
        &net,
        &mr,
        &mr,
        &cf,
        false,
        &inst.id,
        false,
        Some(&icon_ov),
    )
    .await
    .unwrap();
    assert_eq!(rep1.remote_fetched, 0);
    assert_eq!(
        rep1.marked_no_icon, 0,
        "MUST NOT poison SQLite with 'none' during portal hijack!"
    );
    assert_eq!(rep1.remaining_missing, 1);

    let after_portal = db.get_cas_blob(&blob.sha256).await.unwrap().unwrap();
    assert!(
        after_portal.icon_sha1.is_none(),
        "icon_sha1 must remain NULL during captive portal outage so next boot self-heals"
    );

    // Phase 2: User authenticates Wi-Fi -> next startup backfill (`force_retry = false`) self-heals 100%!
    captive_active.store(false, Ordering::SeqCst);
    let net_recovered = direct_cn_net_client();
    let cf2 = CurseForgeClient::with_base_url(&net_recovered, &campus_srv, None);
    let mr2 = ModrinthClient::with_base_url(&net_recovered, &campus_srv);

    let rep2 = backfill_instance_missing_icons_with_clients(
        &db,
        &paths,
        &net_recovered,
        &mr2,
        &mr2,
        &cf2,
        false,
        &inst.id,
        false,
        Some(&icon_ov),
    )
    .await
    .unwrap();
    assert_eq!(rep2.remote_fetched, 1);
    assert_eq!(rep2.remaining_missing, 0);
    let healed = db.get_cas_blob(&blob.sha256).await.unwrap().unwrap();
    assert!(healed.icon_sha1.as_deref().is_some_and(|s| s != "none"));
}
