use std::fs::{self, File};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use core_db::Database;
use core_java::provisioner::adoptium_tuna::{
    build_adoptium_asset_download_request, build_tuna_download_request,
    parse_latest_tuna_adoptium_archive, parse_sha256_checksum_file,
    provision_from_adoptium_with_endpoints,
};
use core_java::provisioner::archive::extract_tar_gz_safe;
use core_java::provisioner::ensure_java_runtime;
use core_java::provisioner::mojang::mojang_component_candidates;
use core_java::scanner::JavaArch;
use core_net::{ExpectedHash, MirrorPreference, NetClient};
use core_types::{AppError, NetworkProxyConfig, ProxyMode, TaskKind, TaskRegistry};
use flate2::Compression;
use flate2::write::GzEncoder;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn build_tar_gz(archive_path: &Path, entries: impl FnOnce(&mut tar::Builder<GzEncoder<File>>)) {
    let f = File::create(archive_path).expect("create tar.gz");
    let enc = GzEncoder::new(f, Compression::default());
    let mut builder = tar::Builder::new(enc);
    entries(&mut builder);
    let enc = builder.into_inner().expect("finish tar");
    enc.finish().expect("finish gz");
}

#[test]
fn tar_gz_extraction_restores_unix_permissions_and_blocks_symlink_escape() {
    let dir = tempfile::tempdir().expect("tempdir");

    // 1. Valid archive with executable file + safe internal relative symlink
    let good_archive = dir.path().join("good.tar.gz");
    build_tar_gz(&good_archive, |b| {
        let data = b"#!/bin/sh\necho ok\n";
        let mut hdr = tar::Header::new_gnu();
        hdr.set_size(data.len() as u64);
        hdr.set_mode(0o755);
        hdr.set_cksum();
        b.append_data(&mut hdr, "jdk/bin/java", &data[..])
            .expect("append bin/java");

        let mut link_hdr = tar::Header::new_gnu();
        link_hdr.set_entry_type(tar::EntryType::Symlink);
        link_hdr.set_size(0);
        link_hdr.set_mode(0o777);
        b.append_link(&mut link_hdr, "jdk/bin/java-link", "java")
            .expect("append safe symlink");
    });

    let out_good = dir.path().join("out_good");
    fs::create_dir_all(&out_good).expect("mkdir");
    extract_tar_gz_safe(&good_archive, &out_good).expect("valid tar.gz must extract");
    assert!(out_good.join("jdk/bin/java").is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(out_good.join("jdk/bin/java"))
            .expect("meta")
            .permissions()
            .mode();
        assert_ne!(mode & 0o111, 0, "Unix +x permission must be restored");
        assert!(
            out_good
                .join("jdk/bin/java-link")
                .symlink_metadata()
                .is_ok()
        );
    }

    // 2. Malicious archive with symlink escaping dst_root (`../../../etc/passwd`)
    let bad_archive = dir.path().join("escape.tar.gz");
    build_tar_gz(&bad_archive, |b| {
        let mut link_hdr = tar::Header::new_gnu();
        link_hdr.set_entry_type(tar::EntryType::Symlink);
        link_hdr.set_size(0);
        b.append_link(&mut link_hdr, "jdk/bin/pwn", "../../../etc/passwd")
            .expect("append bad symlink");
    });

    let out_bad = dir.path().join("out_bad");
    fs::create_dir_all(&out_bad).expect("mkdir");
    let err =
        extract_tar_gz_safe(&bad_archive, &out_bad).expect_err("symlink escape must be rejected");
    assert!(matches!(err, AppError::InvalidPath { .. }));
}

#[test]
fn parses_tuna_adoptium_directory_html_and_selects_latest_archive() {
    let html = r#"
        <html><body>
        <a href="../">../</a>
        <a href="OpenJDK21U-jre_x64_windows_hotspot_21.0.9_10.zip">old</a>
        <a href="OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.msi">msi</a>
        <a href="OpenJDK21U-debugimage_x64_windows_hotspot_21.0.99_1.zip">debug</a>
        <a href="OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.zip">latest</a>
        <a href="OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.zip.sha256.txt">sha</a>
        </body></html>
    "#;
    assert_eq!(
        parse_latest_tuna_adoptium_archive(html, "zip").as_deref(),
        Some("OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.zip")
    );
    assert_eq!(parse_latest_tuna_adoptium_archive(html, "tar.gz"), None);

    // Non-Mojang majors (Java 11/23/24) must return empty Mojang candidates -> Adoptium/TUNA
    assert!(mojang_component_candidates(11).is_empty());
    assert!(mojang_component_candidates(24).is_empty());
    assert!(!mojang_component_candidates(21).is_empty());

    // TUNA `.sha256.txt` parser
    let hex64 = "a".repeat(64);
    assert_eq!(
        parse_sha256_checksum_file(&format!("{hex64}  OpenJDK21U.zip\n")).as_deref(),
        Some(hex64.as_str())
    );
    assert_eq!(parse_sha256_checksum_file("not_a_hash"), None);
}

#[test]
fn extract_tar_gz_safe_blocks_chained_symlink_tar_slip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let outside = dir.path().join("outside_victim.txt");
    fs::write(&outside, b"ORIGINAL_SAFE").unwrap();

    let evil = dir.path().join("chained.tar.gz");
    build_tar_gz(&evil, |b| {
        let mut l1 = tar::Header::new_gnu();
        l1.set_entry_type(tar::EntryType::Symlink);
        l1.set_size(0);
        b.append_link(&mut l1, "a/b", "..").unwrap();

        let mut l2 = tar::Header::new_gnu();
        l2.set_entry_type(tar::EntryType::Symlink);
        l2.set_size(0);
        b.append_link(&mut l2, "a/b/c/d/escape", "../../../../outside_victim.txt")
            .unwrap();

        let payload = b"PWNED";
        let mut fhdr = tar::Header::new_gnu();
        fhdr.set_size(payload.len() as u64);
        fhdr.set_mode(0o644);
        fhdr.set_cksum();
        b.append_data(&mut fhdr, "a/b/c/d/escape", &payload[..])
            .unwrap();
    });

    let out_dir = dir.path().join("extract_root");
    fs::create_dir_all(&out_dir).unwrap();
    let res = extract_tar_gz_safe(&evil, &out_dir);
    assert!(res.is_err(), "chained symlink Tar-Slip must be rejected");
    assert_eq!(
        fs::read(&outside).unwrap(),
        b"ORIGINAL_SAFE",
        "outside file must NEVER be overwritten"
    );
}

#[tokio::test]
async fn pre_cancelled_task_node_returns_canceled_immediately_without_trying_mirrors() {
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

    let mirror_hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = mirror_hits.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            hits_clone.fetch_add(1, Ordering::SeqCst);
            let _ = sock
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n")
                .await;
        }
    });

    let registry = TaskRegistry::new();
    let node = registry.create_task("Provision Java 99", TaskKind::Generic, 1, 0);
    assert!(node.request_cancel(), "pre-cancel TaskNode");

    // 1. Top-level `ensure_java_runtime` must return `Err(AppError::Canceled)` immediately
    let started = Instant::now();
    let res_top = ensure_java_runtime(
        &net,
        &db,
        &dir.path().join("runtimes"),
        99,
        None,
        Some(&node),
    )
    .await;
    assert!(
        matches!(res_top, Err(AppError::Canceled)),
        "expected AppError::Canceled, got {res_top:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(1));

    // 2. Direct TUNA -> Adoptium v3 flow must also abort before touching any mirror
    let base = format!("http://{addr}");
    let res_adopt = provision_from_adoptium_with_endpoints(
        &net,
        &dir.path().join("runtimes"),
        21,
        JavaArch::host_arch(),
        Some(&node),
        &base,
        &base,
    )
    .await;
    assert!(matches!(res_adopt, Err(AppError::Canceled)));
    assert_eq!(
        mirror_hits.load(Ordering::SeqCst),
        0,
        "pre-cancelled task must NEVER query primary or fallback mirrors"
    );
}

#[tokio::test]
async fn adoptium_and_tuna_fallback_refuse_assets_without_valid_sha256_checksum() {
    let dir = tempfile::tempdir().expect("tempdir");
    let dst = dir.path().join("jre.zip");

    // 1. Unit checks on request builders: missing, short, or non-hex SHA-256 MUST be rejected
    assert!(
        build_tuna_download_request("https://example.com/a.zip".into(), None, dst.clone()).is_err()
    );
    assert!(
        build_tuna_download_request(
            "https://example.com/a.zip".into(),
            Some("deadbeef  a.zip"),
            dst.clone()
        )
        .is_err()
    );
    assert!(
        build_adoptium_asset_download_request(
            "https://github.com/adoptium/jre.zip",
            "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
            1024,
            "https://api.adoptium.net/v3/binary/latest",
            MirrorPreference::SmartDomestic,
            dst.clone(),
        )
        .is_err()
    );
    let valid_sha = "b".repeat(64);
    let ok_req = build_tuna_download_request(
        "https://mirrors.tuna.tsinghua.edu.cn/Adoptium/21/jre/x64/windows/OpenJDK21U.zip".into(),
        Some(&format!("{valid_sha} *OpenJDK21U.zip")),
        dst,
    )
    .expect("valid 64-hex SHA-256 must pass");
    assert!(matches!(
        ok_req.expected_hash,
        Some(ExpectedHash::Sha256(_))
    ));

    // 2. End-to-end mock server check:
    //    - TUNA directory lists `OpenJDK21U-jre_...` archive, `.sha256.txt` returns invalid checksum
    //    - Adoptium `/v3/assets/latest/...` returns an asset with empty/invalid checksum
    //    - Binary archive URLs track hit count: MUST remain 0 (never downloaded unverified!)
    let archive_binary_hits = Arc::new(AtomicUsize::new(0));
    let binary_hits_clone = archive_binary_hits.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    tokio::spawn(async move {
        let ext = if cfg!(target_os = "windows") {
            "zip"
        } else {
            "tar.gz"
        };
        let archive_name = format!("OpenJDK21U-jre_x64_hotspot_21.0.5_11.{ext}");
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 2048];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req_line = String::from_utf8_lossy(&buf[..n]);
            let path = req_line
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("");

            if path.ends_with(".sha256.txt") {
                let body = "not-a-valid-sha256-digest";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            } else if path.starts_with("/tuna/") && path.ends_with('/') {
                let html = format!(r#"<html><body><a href="{archive_name}">jre</a></body></html>"#);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{html}",
                    html.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            } else if path.starts_with("/adopt/v3/assets/") {
                let json = format!(
                    r#"[{{"binary":{{"package":{{"checksum":"invalid_short_hex","link":"http://{addr}/binary/{archive_name}","size":128}}}}}}]"#
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{json}",
                    json.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            } else {
                // Any request to `/tuna/.../*.zip`, `/binary/...`, or `/adopt/v3/binary/latest/...`
                binary_hits_clone.fetch_add(1, Ordering::SeqCst);
                let payload = b"UNVERIFIED_BINARY_PAYLOAD";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
                    payload.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.write_all(payload).await;
            }
        }
    });

    let net = NetClient::new(
        &NetworkProxyConfig {
            mode: ProxyMode::Direct,
            url: None,
        },
        MirrorPreference::SmartDomestic,
        4,
    )
    .expect("net");

    let tuna_base = format!("http://{addr}/tuna");
    let adopt_base = format!("http://{addr}/adopt");
    let err = provision_from_adoptium_with_endpoints(
        &net,
        &dir.path().join("runtimes"),
        21,
        JavaArch::host_arch(),
        None,
        &tuna_base,
        &adopt_base,
    )
    .await
    .expect_err("provisioning without valid 64-hex SHA-256 MUST fail");

    assert!(
        matches!(err, AppError::Network { .. }),
        "expected AppError::Network refusing unhashed runtime, got {err:?}"
    );
    assert_eq!(
        archive_binary_hits.load(Ordering::SeqCst),
        0,
        "unhashed JRE binary endpoint MUST NEVER be downloaded"
    );
}
