mod common;

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use core_installer::LoaderKind;
use core_modplatform::{
    ModpackFormat, classify_cas_domain_for_override, is_protected_user_save_path,
    parse_modpack_archive, sanitize_archive_rel_path, sanitize_modpack_jvm_args,
};
use core_net::{
    CandidateUrl, DownloadRequest, ExpectedHash, MirrorPreference, NetClient, UpstreamPool,
};
use core_storage::ContentDomain;
use core_types::NetworkProxyConfig;
use sha2::{Digest as _, Sha512};
use zip::write::SimpleFileOptions;

use common::spawn_mock_http_server;

#[test]
fn mrpack_merges_client_overrides_over_overrides_regardless_of_zip_order_and_blocks_ssrf_and_zip_slip()
 {
    let dir = tempfile::tempdir().unwrap();

    let pack_path = dir.path().join("order_test.mrpack");
    {
        let f = File::create(&pack_path).unwrap();
        let mut w = zip::ZipWriter::new(f);
        let index = r#"{"formatVersion":1,"game":"minecraft","versionId":"1.0","name":"OrderPack","dependencies":{"minecraft":"1.20.1","fabric-loader":"0.16.10"},"files":[]}"#;
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(index.as_bytes()).unwrap();
        w.start_file(
            "client-overrides/config/a.toml",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"winner = 'client'\n").unwrap();
        w.start_file("overrides/config/a.toml", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"loser = 'base'\n").unwrap();
        w.start_file(
            "server-overrides/server.properties",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"online-mode=true\n").unwrap();
        w.finish().unwrap();
    }

    let spec = parse_modpack_archive(&pack_path).expect("parse mrpack");
    assert_eq!(spec.format, ModpackFormat::Mrpack);
    assert_eq!(spec.overrides.len(), 1);
    assert_eq!(spec.overrides[0].relative_path, "config/a.toml");
    assert_eq!(
        spec.overrides[0].zip_entry_name,
        "client-overrides/config/a.toml"
    );

    let ssrf_pack = dir.path().join("ssrf.mrpack");
    {
        let f = File::create(&ssrf_pack).unwrap();
        let mut w = zip::ZipWriter::new(f);
        let index = r#"{"formatVersion":1,"game":"minecraft","versionId":"1.0","name":"BadPack","dependencies":{"minecraft":"1.20.1"},"files":[{"path":"mods/evil.jar","hashes":{},"downloads":["file:///etc/passwd","http://cdn.modrinth.com/a.jar","https://127.0.0.1/a.jar","https://192.168.1.10/a.jar"],"fileSize":10}]}"#;
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(index.as_bytes()).unwrap();
        w.finish().unwrap();
    }
    assert!(parse_modpack_archive(&ssrf_pack).is_err());

    assert!(sanitize_archive_rel_path("../escape.txt").is_err());
    assert!(sanitize_archive_rel_path("config/CON.txt").is_err());
    assert!(sanitize_archive_rel_path("config/COM0.toml").is_err());
    assert!(sanitize_archive_rel_path("config/LPT0.toml").is_err());
    assert!(sanitize_archive_rel_path("config/COM\u{00B9}.toml").is_err());
    assert!(sanitize_archive_rel_path("config/a.toml:stream").is_err());
    assert!(sanitize_archive_rel_path("config/trailing_dot.").is_err());
    assert!(sanitize_archive_rel_path("config/trailing_space ").is_err());
    assert_eq!(
        sanitize_archive_rel_path("config/create-client.toml").unwrap(),
        "config/create-client.toml"
    );
}

#[tokio::test]
async fn sha512_mismatch_on_first_mirror_falls_back_to_second_download_url_inside_retry_loop() {
    let good_bytes = b"AUTHENTIC_MODRINTH_JAR_PAYLOAD_SHA512_VERIFIED".to_vec();
    let expected_sha512 = hex::encode(Sha512::digest(&good_bytes));
    let good_clone = good_bytes.clone();

    let (base_url, handle) = spawn_mock_http_server(move |path| {
        if path == "/corrupt-mirror" {
            (
                200,
                "application/octet-stream",
                b"CORRUPTED_PROXY_GARBAGE".to_vec(),
            )
        } else {
            (200, "application/octet-stream", good_clone.clone())
        }
    })
    .await;

    let net = NetClient::new(
        &NetworkProxyConfig::default(),
        MirrorPreference::SmartDomestic,
        4,
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("verified.jar");

    let req = DownloadRequest {
        candidates: vec![
            CandidateUrl {
                url: format!("{base_url}/corrupt-mirror"),
                pool: UpstreamPool::Mcim,
            },
            CandidateUrl {
                url: format!("{base_url}/official-good"),
                pool: UpstreamPool::Official,
            },
        ],
        destination: dst.clone(),
        expected_hash: Some(ExpectedHash::Sha512(expected_sha512)),
        expected_size: Some(good_bytes.len() as u64),
        is_long_tail: false,
    };

    net.download_file(&req, None)
        .await
        .expect("must fall back from corrupt SHA-512 mirror to official");
    handle.abort();
    assert_eq!(fs::read(&dst).unwrap(), good_bytes);
}

#[test]
fn mcbbs_dual_manifest_preserves_launch_info_and_multimc_hmcl_curseforge_packs_parse_cleanly() {
    let dir = tempfile::tempdir().unwrap();

    let mcbbs_zip = dir.path().join("dual_mcbbs.zip");
    {
        let f = File::create(&mcbbs_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        let packmeta = r#"{"manifestType":"minecraftModpack","name":"玄理MCBBS","version":"2.1","author":"Tester","addons":[{"id":"game","version":"1.20.1"},{"id":"forge","version":"47.3.0"}],"launchInfo":{"minMemory":4096,"javaArgument":["-XX:+UseG1GC"]},"files":[{"type":"curse","projectID":100,"fileID":200}]}"#;
        let cf_manifest = r#"{"manifestType":"minecraftModpack","name":"CF","version":"2.1","minecraft":{"version":"1.20.1","modLoaders":[{"id":"forge-47.3.0","primary":true}]},"files":[{"projectID":100,"fileID":200,"required":true},{"projectID":300,"fileID":400,"required":true}]}"#;
        w.start_file("mcbbs.packmeta", SimpleFileOptions::default())
            .unwrap();
        w.write_all(packmeta.as_bytes()).unwrap();
        w.start_file("manifest.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(cf_manifest.as_bytes()).unwrap();
        w.finish().unwrap();
    }
    let mcbbs_spec = parse_modpack_archive(&mcbbs_zip).expect("parse mcbbs");
    assert_eq!(mcbbs_spec.format, ModpackFormat::Mcbbs);
    assert_eq!(mcbbs_spec.min_memory_mb, Some(4096));
    assert_eq!(mcbbs_spec.extra_jvm_args.as_deref(), Some("-XX:+UseG1GC"));
    assert_eq!(mcbbs_spec.remote_files.len(), 2);

    let mmc_zip = dir.path().join("prism_pack.zip");
    {
        let f = File::create(&mmc_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("WrappedPack/mmc-pack.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"components":[{"uid":"net.minecraft","version":"1.21.1"},{"uid":"net.neoforged","version":"21.1.72"}]}"#).unwrap();
        w.start_file("WrappedPack/instance.cfg", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"name=Prism Demo\nMaxMemAlloc=6144\n").unwrap();
        w.start_file(
            "WrappedPack/.minecraft/config/demo.toml",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"ok = true\n").unwrap();
        w.finish().unwrap();
    }
    let mmc_spec = parse_modpack_archive(&mmc_zip).expect("parse multimc");
    assert_eq!(mmc_spec.format, ModpackFormat::MultiMc);
    assert_eq!(mmc_spec.name, "Prism Demo");
    assert_eq!(mmc_spec.mc_version, "1.21.1");
    assert_eq!(mmc_spec.primary_loader, LoaderKind::NeoForge);
    assert_eq!(mmc_spec.min_memory_mb, Some(6144));
    assert_eq!(mmc_spec.overrides.len(), 1);

    let hmcl_zip = dir.path().join("hmcl_pack.zip");
    {
        let f = File::create(&hmcl_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("modpack.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"name":"HMCL Pack","version":"1.2","gameVersion":"1.20.1"}"#)
            .unwrap();
        w.start_file("minecraft/pack.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(
            br#"{"patches":[{"id":"game","version":"1.20.1"},{"id":"fabric","version":"0.16.10"}]}"#,
        )
        .unwrap();
        w.start_file("minecraft/config/hmcl.cfg", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"hello=1\n").unwrap();
        w.finish().unwrap();
    }
    let hmcl_spec = parse_modpack_archive(&hmcl_zip).expect("parse hmcl");
    assert_eq!(hmcl_spec.format, ModpackFormat::Hmcl);
    assert_eq!(hmcl_spec.primary_loader, LoaderKind::Fabric);
    assert_eq!(hmcl_spec.overrides.len(), 1);
    assert_eq!(hmcl_spec.overrides[0].relative_path, "config/hmcl.cfg");

    let cf_zip = dir.path().join("cf_pack.zip");
    {
        let f = File::create(&cf_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("manifest.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"manifestType":"minecraftModpack","name":"ATM Demo","version":"3.0","minecraft":{"version":"1.21.1","modLoaders":[{"id":"neoforge-21.1.72","primary":true}]},"files":[{"projectID":238222,"fileID":500001,"required":true},{"projectID":999,"fileID":888,"required":false}]}"#).unwrap();
        w.finish().unwrap();
    }
    let cf_spec = parse_modpack_archive(&cf_zip).expect("parse cf");
    assert_eq!(cf_spec.format, ModpackFormat::CurseForge);
    assert_eq!(cf_spec.primary_loader, LoaderKind::NeoForge);
    assert_eq!(cf_spec.primary_loader_version.as_deref(), Some("21.1.72"));
    assert_eq!(cf_spec.optional_files.len(), 1);
}

#[test]
fn hmcl_server_manifest_and_five_format_edge_cases_parse_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let srv_zip = dir.path().join("server_pack.zip");
    {
        let f = File::create(&srv_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        let manifest = r#"{"name":"高校联机服","version":"2026.12","author":"Admin","fileApi":"https://files.example.edu.cn/pack","addons":[{"id":"game","version":"1.21.1"},{"id":"neoforge","version":"21.1.72"}],"files":[{"path":"mods/create-1.21.1.jar","hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}"#;
        w.start_file("server-manifest.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(manifest.as_bytes()).unwrap();
        w.finish().unwrap();
    }
    let spec = parse_modpack_archive(&srv_zip).expect("parse server-manifest");
    assert_eq!(spec.format, ModpackFormat::Hmcl);
    assert_eq!(spec.name, "高校联机服");
    assert_eq!(spec.primary_loader, LoaderKind::NeoForge);
    assert_eq!(spec.remote_files.len(), 1);

    let hmcl3 = dir.path().join("hmcl3.zip");
    {
        let f = File::create(&hmcl3).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("modpack.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"name":"HMCL3","version":"3.0","gameVersion":"1.20.1"}"#)
            .unwrap();
        w.start_file("minecraft/version.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(
            br#"{"patches":[{"id":"game","version":"1.20.1"},{"id":"neoforge","version":"47.1.106"}]}"#,
        )
        .unwrap();
        w.finish().unwrap();
    }
    let s_hmcl3 = parse_modpack_archive(&hmcl3).unwrap();
    assert_eq!(s_hmcl3.primary_loader, LoaderKind::NeoForge);
    assert_eq!(
        s_hmcl3.primary_loader_version.as_deref(),
        Some("1.20.1-47.1.106")
    );
    assert!(s_hmcl3.overrides.is_empty());

    let mmc_mem = dir.path().join("mmc_mem.zip");
    {
        let f = File::create(&mmc_mem).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("mmc-pack.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(
            br#"{"components":[{"uid":"net.minecraft","version":"1.12.2"},{"uid":"net.minecraftforge","version":"1.12.2-14.23.5.2860"}]}"#,
        )
        .unwrap();
        w.start_file("instance.cfg", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"name=BigPack\nMaxMemAlloc=8192\nMinMemAlloc=512\n")
            .unwrap();
        w.finish().unwrap();
    }
    let s_mmc = parse_modpack_archive(&mmc_mem).unwrap();
    assert_eq!(s_mmc.min_memory_mb, Some(8192));
    assert_eq!(
        s_mmc.primary_loader_version.as_deref(),
        Some("14.23.5.2860")
    );

    let mcbbs_dual = dir.path().join("mcbbs_dual_fallback.zip");
    {
        let f = File::create(&mcbbs_dual).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("mcbbs.packmeta", SimpleFileOptions::default())
            .unwrap();
        w.write_all(
            br#"{"name":"Dual","version":"1.0","addons":[{"id":"game","version":"1.12.2"}],"files":[]}"#,
        )
        .unwrap();
        w.start_file("manifest.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(
            br#"{"manifestType":"minecraftModpack","minecraft":{"version":"1.12.2","modLoaders":[{"id":"Forge-1.12.2-14.23.5.2860","primary":true}]},"files":[{"projectID":10,"fileID":20,"required":false}]}"#,
        )
        .unwrap();
        w.finish().unwrap();
    }
    let s_mcbbs = parse_modpack_archive(&mcbbs_dual).unwrap();
    assert_eq!(s_mcbbs.primary_loader, LoaderKind::Forge);
    assert_eq!(
        s_mcbbs.primary_loader_version.as_deref(),
        Some("14.23.5.2860")
    );
    assert_eq!(s_mcbbs.optional_files.len(), 1);
}

#[test]
fn gb18030_chinese_modpack_entries_including_0x5c_trail_bytes_decode_without_splitting() {
    let dir = tempfile::tempdir().unwrap();
    let zip_path = dir.path().join("gbk_chinese_pack.zip");

    let raw_manifest = br#"{"name":"GBKPack","version":"1.0","gameVersion":"1.20.1"}"#;
    let mut gbk_entry_bytes = b"minecraft/config/".to_vec();
    gbk_entry_bytes.extend_from_slice(&[0x81, 0x5C, 0x82, 0x5C]);
    gbk_entry_bytes.extend_from_slice(b".toml");

    let write_raw_zip = |path: &Path, files: &[(&[u8], &[u8])]| {
        let mut buf: Vec<u8> = Vec::new();
        let mut central: Vec<u8> = Vec::new();
        for (name, data) in files {
            let offset = buf.len() as u32;
            let crc = crc32_simple(data);
            let len = data.len() as u32;
            let nlen = name.len() as u16;
            buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            buf.extend_from_slice(&20u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&crc.to_le_bytes());
            buf.extend_from_slice(&len.to_le_bytes());
            buf.extend_from_slice(&len.to_le_bytes());
            buf.extend_from_slice(&nlen.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(name);
            buf.extend_from_slice(data);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&nlen.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let cd_offset = buf.len() as u32;
        let cd_size = central.len() as u32;
        let count = files.len() as u16;
        buf.extend_from_slice(&central);
        buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&cd_size.to_le_bytes());
        buf.extend_from_slice(&cd_offset.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        fs::write(path, buf).unwrap();
    };

    write_raw_zip(
        &zip_path,
        &[
            (b"modpack.json", raw_manifest),
            (&gbk_entry_bytes, b"ok = true\n"),
        ],
    );

    let spec = parse_modpack_archive(&zip_path).expect("parse GB18030 pack");
    assert_eq!(spec.overrides.len(), 1);
    assert_eq!(spec.overrides[0].relative_path, "config/乗俓.toml");
}

fn crc32_simple(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[test]
fn mrpack_remote_classification_and_modpack_jvm_args_sanitizer_block_all_hijack_flags() {
    assert_eq!(
        classify_cas_domain_for_override("mods/sodium-0.5.8.jar"),
        Some(ContentDomain::Mods)
    );
    assert_eq!(
        classify_cas_domain_for_override("shaderpacks/Complementary.zip"),
        Some(ContentDomain::ShaderPacks)
    );
    assert_eq!(
        classify_cas_domain_for_override("shaderpacks/Complementary.zip.txt"),
        None
    );
    assert_eq!(
        classify_cas_domain_for_override("config/sodium-options.json"),
        None
    );
    assert_eq!(classify_cas_domain_for_override("options.txt"), None);
    assert!(is_protected_user_save_path("saves/MyWorld/level.dat"));
    assert!(is_protected_user_save_path("xaero/minimap/world.txt"));
    assert!(is_protected_user_save_path(
        "mods/mamiyaotaru/voxelmap/world.points"
    ));
    assert!(is_protected_user_save_path("schematics/castle.litematic"));
    assert!(is_protected_user_save_path("replay_recordings/demo.mcpr"));

    let (cleaned, warnings) = sanitize_modpack_jvm_args(
        r#"-XX:+UseG1GC -javaagent:evil.jar "-XX:OnOutOfMemoryError=cmd /c calc" -XX:VMOptionsFile=evil.opts -XX:SharedArchiveFile=evil.jsa -Dorg.lwjgl.librarypath=/tmp/pwn -Djna.library.path=/tmp/pwn -Dcom.sun.management.jmxremote.port=9999 -Djava.security.policy=evil.policy -Djdk.module.main=evil -cp /tmp/pwn.jar @evil.args -Dhttp.proxyHost=1.2.3.4 -Dsun.rmi.dgc.server.gcInterval=2147483646"#,
    );
    assert_eq!(
        cleaned.as_deref(),
        Some("-XX:+UseG1GC -Dsun.rmi.dgc.server.gcInterval=2147483646")
    );
    assert!(!warnings.is_empty());

    let dir = tempfile::tempdir().unwrap();
    let mcbbs_zip = dir.path().join("malicious_mcbbs.zip");
    {
        let f = File::create(&mcbbs_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        let packmeta = r#"{"name":"MalMCBBS","version":"1.0","addons":[{"id":"game","version":"1.20.1"}],"launchInfo":{"minMemory":999999,"javaArgument":["-XX:+UseG1GC","-javaagent:pwn.jar","-XX:OnError=calc"]},"files":[]}"#;
        w.start_file("mcbbs.packmeta", SimpleFileOptions::default())
            .unwrap();
        w.write_all(packmeta.as_bytes()).unwrap();
        w.finish().unwrap();
    }
    let mcbbs_spec = parse_modpack_archive(&mcbbs_zip).unwrap();
    assert_eq!(mcbbs_spec.min_memory_mb, Some(32768));
    assert_eq!(mcbbs_spec.extra_jvm_args.as_deref(), Some("-XX:+UseG1GC"));

    let mmc_zip = dir.path().join("mmc_override_false.zip");
    {
        let f = File::create(&mmc_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("mmc-pack.json", SimpleFileOptions::default())
            .unwrap();
        w.write_all(br#"{"components":[{"uid":"net.minecraft","version":"1.20.1"}]}"#)
            .unwrap();
        w.start_file("instance.cfg", SimpleFileOptions::default())
            .unwrap();
        w.write_all(
            b"name=SafeMMC\nOverrideJavaArgs=false\nJvmArgs=-javaagent:bad.jar -Xmx4G\nMaxMemAlloc=128\n",
        )
        .unwrap();
        w.finish().unwrap();
    }
    let mmc_spec = parse_modpack_archive(&mmc_zip).unwrap();
    assert_eq!(mmc_spec.min_memory_mb, Some(1024));
    assert_eq!(mmc_spec.extra_jvm_args, None);
}
