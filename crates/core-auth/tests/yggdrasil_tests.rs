use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use core_auth::yggdrasil::agent_jar::{
    build_authlib_injector_download_candidates,
    build_authlib_injector_download_candidates_with_pref, build_authlib_injector_jvm_args,
    build_authlib_injector_metadata_candidates, find_latest_local_authlib_jar,
    is_clean_javaagent_ascii_path, sha256_hex,
};
use core_auth::yggdrasil::ssrf::validate_redirect_hop;
use core_auth::yggdrasil::{
    discover_and_save_yggdrasil_server, normalize_api_root, parse_authlib_dnd_uri,
};
use core_db::Database;
use core_net::{MirrorPreference, NetClient, UpstreamPool, verify_file_sha256};
use core_types::{AppError, NetworkProxyConfig, ProxyMode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

#[test]
fn normalizes_yggdrasil_api_root_and_parses_dnd_uri() {
    assert_eq!(
        normalize_api_root("littleskin.cn/api/yggdrasil").expect("norm"),
        "https://littleskin.cn/api/yggdrasil/"
    );
    assert_eq!(
        normalize_api_root("https://example.com/api///").expect("norm"),
        "https://example.com/api/"
    );
    assert_eq!(
        normalize_api_root("http://192.168.1.50:8080/api/yggdrasil").expect("lan"),
        "http://192.168.1.50:8080/api/yggdrasil/"
    );
    assert!(normalize_api_root("file:///etc/passwd").is_err());

    let parsed = parse_authlib_dnd_uri(
        "authlib-injector:yggdrasil-server:https%3A%2F%2Flittleskin.cn%2Fapi%2Fyggdrasil%2F",
    );
    assert_eq!(
        parsed.as_deref(),
        Some("https://littleskin.cn/api/yggdrasil/")
    );

    // Also handles unencoded URLs
    let unencoded = parse_authlib_dnd_uri(
        "authlib-injector:yggdrasil-server:https://littleskin.cn/api/yggdrasil",
    );
    assert_eq!(
        unencoded.as_deref(),
        Some("https://littleskin.cn/api/yggdrasil")
    );
}

#[tokio::test]
async fn yggdrasil_discovery_blocks_redirect_ssrf_to_imds_and_loopback() {
    // Static validation checks for IMDS variants (AWS IPv4, Alibaba, IPv6 mapped, trailing dot GCP, creds)
    assert!(normalize_api_root("http://169.254.169.254/latest/").is_err());
    assert!(normalize_api_root("http://100.100.100.200/latest/").is_err());
    assert!(normalize_api_root("http://[::ffff:169.254.169.254]/").is_err());
    assert!(normalize_api_root("http://metadata.google.internal./").is_err());
    assert!(normalize_api_root("https://user:pass@littleskin.cn/api/yggdrasil").is_err());

    // Public -> loopback redirect check
    let public = Url::parse("https://evil-skin.example.com/").unwrap();
    let loopback = Url::parse("http://127.0.0.1:6379/").unwrap();
    assert!(validate_redirect_hop(&public, &loopback).is_err());

    // Live server check: internal victim listener on another loopback port MUST NEVER be touched!
    let victim_hits = Arc::new(AtomicUsize::new(0));
    let victim_hits_clone = victim_hits.clone();
    let victim_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind victim");
    let victim_addr = victim_listener.local_addr().expect("victim addr");
    tokio::spawn(async move {
        while let Ok((mut s, _)) = victim_listener.accept().await {
            victim_hits_clone.fetch_add(1, Ordering::SeqCst);
            let _ = s
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                .await;
        }
    });

    // Malicious redirector 1: HTTP 302 to AWS IMDS 169.254.169.254
    let redir_imds = TcpListener::bind("127.0.0.1:0").await.expect("bind imds");
    let redir_imds_addr = redir_imds.local_addr().expect("imds addr");
    tokio::spawn(async move {
        while let Ok((mut s, _)) = redir_imds.accept().await {
            let mut buf = [0u8; 512];
            let _ = s.read(&mut buf).await;
            let _ = s
                .write_all(
                    b"HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\n\r\n",
                )
                .await;
        }
    });

    // Malicious redirector 2: ALI header pointing to a different local port (victim)
    let redir_ali = TcpListener::bind("127.0.0.1:0").await.expect("bind ali");
    let redir_ali_addr = redir_ali.local_addr().expect("ali addr");
    tokio::spawn(async move {
        while let Ok((mut s, _)) = redir_ali.accept().await {
            let mut buf = [0u8; 512];
            let _ = s.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nX-Authlib-Injector-API-Location: http://{victim_addr}/secret\r\nContent-Length: 2\r\n\r\n{{}}"
            );
            let _ = s.write_all(resp.as_bytes()).await;
        }
    });

    let dir = tempfile::tempdir().expect("tempdir");
    let db = Database::connect_and_migrate(&dir.path().join("db.sqlite"), &dir.path().join("b"))
        .await
        .expect("db");
    let net = NetClient::new(
        &NetworkProxyConfig {
            mode: ProxyMode::Direct,
            url: None,
        },
        MirrorPreference::SmartDomestic,
        4,
    )
    .expect("net");

    let err1 = discover_and_save_yggdrasil_server(&net, &db, &format!("http://{redir_imds_addr}/"))
        .await
        .expect_err("302 redirect to IMDS must be blocked");
    assert!(matches!(err1, AppError::Validation(_)));

    let err2 = discover_and_save_yggdrasil_server(&net, &db, &format!("http://{redir_ali_addr}/"))
        .await
        .expect_err("ALI redirect to another loopback port must be blocked");
    assert!(matches!(err2, AppError::Validation(_)));
    assert_eq!(
        victim_hits.load(Ordering::SeqCst),
        0,
        "SSRF check MUST block BEFORE connecting to victim port"
    );
}

#[test]
fn authlib_injector_candidate_builder_honors_official_only_and_smart_domestic() {
    let official = "https://authlib-injector.yushi.moe/artifact/55/authlib-injector-1.2.5.jar";
    let bmcl = "https://bmclapi2.bangbang93.com/mirrors/authlib-injector/artifact/55/authlib-injector-1.2.5.jar";

    let from_official = build_authlib_injector_download_candidates(official);
    assert_eq!(from_official.len(), 2);
    assert_eq!(from_official[0].pool, UpstreamPool::Bmclapi);
    assert_eq!(from_official[0].url, bmcl);
    assert_eq!(from_official[1].pool, UpstreamPool::Official);
    assert_eq!(from_official[1].url, official);

    let from_bmcl = build_authlib_injector_download_candidates(bmcl);
    assert_eq!(from_bmcl.len(), 2);
    assert_eq!(from_bmcl[0].pool, UpstreamPool::Bmclapi);
    assert_eq!(from_bmcl[0].url, bmcl);
    assert_eq!(from_bmcl[1].pool, UpstreamPool::Official);
    assert_eq!(from_bmcl[1].url, official);

    let custom = "https://mirror.example.org/authlib-injector-1.2.5.jar";
    let from_custom = build_authlib_injector_download_candidates(custom);
    assert_eq!(from_custom.len(), 1);
    assert_eq!(from_custom[0].pool, UpstreamPool::Official);
    assert_eq!(from_custom[0].url, custom);

    // `MirrorPreference::OfficialOnly` MUST omit `bmclapi2.bangbang93.com` completely!
    let meta_official = build_authlib_injector_metadata_candidates(MirrorPreference::OfficialOnly);
    assert_eq!(meta_official.len(), 1);
    assert_eq!(meta_official[0].pool, UpstreamPool::Official);
    assert!(!meta_official[0].url.contains("bmclapi2.bangbang93.com"));
    assert!(meta_official[0].url.contains("authlib-injector.yushi.moe"));

    let dl_official_from_bmcl =
        build_authlib_injector_download_candidates_with_pref(bmcl, MirrorPreference::OfficialOnly);
    assert_eq!(dl_official_from_bmcl.len(), 1);
    assert_eq!(dl_official_from_bmcl[0].pool, UpstreamPool::Official);
    assert_eq!(dl_official_from_bmcl[0].url, official);
    assert!(
        !dl_official_from_bmcl[0]
            .url
            .contains("bmclapi2.bangbang93.com")
    );
}

#[test]
fn find_latest_local_authlib_jar_compares_semantic_numeric_versions() {
    let dir = tempfile::tempdir().expect("tempdir");
    for name in [
        "authlib-injector-1.2.2.jar",
        "authlib-injector-1.2.5.jar",
        "authlib-injector-1.2.10.jar",
        "authlib-injector-1.2.9.jar",
        "authlib-injector-1.2.10-beta.1.jar",
    ] {
        fs::write(dir.path().join(name), b"jar-stub").expect("write jar");
    }

    let picked = find_latest_local_authlib_jar(dir.path()).expect("must find jar");
    assert_eq!(
        picked.file_name().and_then(|n| n.to_str()),
        Some("authlib-injector-1.2.10.jar"),
        "semantic [1, 2, 10] stable must beat [1, 2, 5], [1, 2, 9], and [1, 2, 10]-beta.1"
    );
}

#[test]
fn springboard_handles_exclamation_non_ascii_and_sha256_verification() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let risky_dir = dir.path().join("中文!路径=测试");
    fs::create_dir_all(&risky_dir).expect("mkdir");
    let src_jar = risky_dir.join("authlib-injector-1.2.10.jar");
    let payload = b"PK\x03\x04mock-authlib-injector-payload";
    fs::write(&src_jar, payload).expect("write jar");
    let expected_hash = sha256_hex(payload);
    assert!(verify_file_sha256(&src_jar, &expected_hash).expect("verify"));

    let args = build_authlib_injector_jvm_args(
        &src_jar,
        "https://littleskin.cn/api/yggdrasil/",
        r#"{"meta":{"serverName":"LittleSkin"}}"#,
    )
    .expect("build javaagent args");

    let javaagent_arg = &args[0];
    let jar_part = javaagent_arg
        .strip_prefix("-javaagent:")
        .and_then(|s| s.strip_suffix("=https://littleskin.cn/api/yggdrasil/"))
        .expect("javaagent format");
    assert!(
        is_clean_javaagent_ascii_path(jar_part),
        "resolved javaagent path must be pure ASCII without `!` or `=`, got {jar_part}"
    );

    #[cfg(target_os = "windows")]
    {
        use core_auth::yggdrasil::agent_jar::stage_jar_into_windows_shared_root;
        let shared_root = dir.path().join("shared_runtime");
        // Stage once
        let staged1 =
            stage_jar_into_windows_shared_root(&src_jar, &shared_root).expect("stage shared 1");
        assert!(staged1.is_file());
        assert!(
            fs::metadata(&staged1).unwrap().permissions().readonly(),
            "shared springboard target MUST have read-only attribute set"
        );
        // Stage again with identical contents: must unlink pre-existing read-only file, rewrite
        // atomically from fresh SHA-256 verified .tmp, and re-apply read-only attribute!
        let staged2 =
            stage_jar_into_windows_shared_root(&src_jar, &shared_root).expect("stage shared 2");
        assert_eq!(staged1, staged2);
        assert!(fs::metadata(&staged2).unwrap().permissions().readonly());
        assert!(verify_file_sha256(&staged2, &expected_hash).unwrap());
    }
}
