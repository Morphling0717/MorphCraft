use std::fs::{self, File};
use std::io::Write;

use core_installer::loaders::optifine::extract_optifine_adloadx_url;
use core_installer::{parse_optifine_config_class, strip_zip_entries_raw_copy};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

fn build_synthetic_config_class(mc: &str, ed: &str, rel: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0xCAFE_BABEu32.to_be_bytes());
    bytes.extend_from_slice(&0u16.to_be_bytes());
    bytes.extend_from_slice(&65u16.to_be_bytes());

    let utf8s = [
        "MC_VERSION",
        mc,
        "OF_EDITION",
        ed,
        "OF_RELEASE",
        rel,
        "ConstantValue",
        "Ljava/lang/String;",
    ];
    let cp_count: u16 = 15;
    bytes.extend_from_slice(&cp_count.to_be_bytes());
    for s in utf8s {
        bytes.push(1);
        bytes.extend_from_slice(&(s.len() as u16).to_be_bytes());
        bytes.extend_from_slice(s.as_bytes());
    }
    for u_idx in [2u16, 4, 6] {
        bytes.push(8);
        bytes.extend_from_slice(&u_idx.to_be_bytes());
    }
    bytes.push(5);
    bytes.extend_from_slice(&42u64.to_be_bytes());
    bytes.push(7);
    bytes.extend_from_slice(&1u16.to_be_bytes());

    bytes.extend_from_slice(&0u16.to_be_bytes());
    bytes.extend_from_slice(&14u16.to_be_bytes());
    bytes.extend_from_slice(&14u16.to_be_bytes());
    bytes.extend_from_slice(&0u16.to_be_bytes());

    bytes.extend_from_slice(&3u16.to_be_bytes());
    for (name_i, str_i) in [(1u16, 9u16), (3, 10), (5, 11)] {
        bytes.extend_from_slice(&0x0019u16.to_be_bytes());
        bytes.extend_from_slice(&name_i.to_be_bytes());
        bytes.extend_from_slice(&8u16.to_be_bytes());
        bytes.extend_from_slice(&1u16.to_be_bytes());
        bytes.extend_from_slice(&7u16.to_be_bytes());
        bytes.extend_from_slice(&2u32.to_be_bytes());
        bytes.extend_from_slice(&str_i.to_be_bytes());
    }
    bytes
}

#[test]
fn parses_synthetic_optifine_config_class_and_blocks_traversal_constants() {
    let bytes = build_synthetic_config_class("1.20.4", "HD_U", "I7");
    let meta = parse_optifine_config_class(&bytes).unwrap();
    assert_eq!(meta.mc_version, "1.20.4");
    assert_eq!(meta.of_edition, "HD_U");
    assert_eq!(meta.of_release, "I7");
    assert_eq!(meta.full_version_id(), "1.20.4_HD_U_I7");

    let evil_mc = build_synthetic_config_class("../../evil", "HD_U", "I7");
    assert!(
        parse_optifine_config_class(&evil_mc).is_err(),
        "path traversal inside Config.class MC_VERSION must be rejected"
    );
    let evil_rel = build_synthetic_config_class("1.20.4", "HD_U", "../I7");
    assert!(
        parse_optifine_config_class(&evil_rel).is_err(),
        "path traversal inside Config.class OF_RELEASE must be rejected"
    );
}

#[test]
fn strips_mods_toml_via_raw_copy_leaving_services_intact() {
    let dir = tempfile::tempdir().unwrap();
    let jar = dir.path().join("OptiFine-test.jar");
    {
        let f = File::create(&jar).unwrap();
        let mut w = ZipWriter::new(f);
        w.start_file("META-INF/mods.toml", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"modLoader=\"javafml\"").unwrap();
        w.start_file(
            "META-INF/services/cpw.mods.modlauncher.api.ITransformationService",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.write_all(b"optifine.OptiFineTransformationService")
            .unwrap();
        w.finish().unwrap();
    }

    let stripped = strip_zip_entries_raw_copy(&jar, &["META-INF/mods.toml"]).unwrap();
    assert!(stripped);

    let f = File::open(&jar).unwrap();
    let mut archive = ZipArchive::new(f).unwrap();
    assert!(archive.by_name("META-INF/mods.toml").is_err());
    assert!(
        archive
            .by_name("META-INF/services/cpw.mods.modlauncher.api.ITransformationService")
            .is_ok()
    );
}

#[test]
fn extracts_optifine_adloadx_download_href() {
    let html = r#"<a href='downloadx?f=OptiFine_1.20.1_HD_U_I6.jar&amp;x=d05d9ae27121b30b85d8a2ec652ed22d' onclick='onDownload()'>Download</a>"#;
    assert_eq!(
        extract_optifine_adloadx_url(html).as_deref(),
        Some(
            "https://optifine.net/downloadx?f=OptiFine_1.20.1_HD_U_I6.jar&x=d05d9ae27121b30b85d8a2ec652ed22d"
        )
    );
}

#[test]
fn strip_zip_entries_succeeds_on_readonly_copied_optifine_jar() {
    let dir = tempfile::tempdir().unwrap();
    let src_jar = dir.path().join("readonly_source_optifine.jar");
    {
        let f = File::create(&src_jar).unwrap();
        let mut w = ZipWriter::new(f);
        w.start_file("META-INF/mods.toml", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"modLoader=\"javafml\"").unwrap();
        w.start_file("optifine/Patcher.class", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"\xCA\xFE\xBA\xBE").unwrap();
        w.finish().unwrap();
    }
    let mut perms = fs::metadata(&src_jar).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&src_jar, perms).unwrap();

    let copied = dir.path().join("OptiFine-copied.jar");
    fs::copy(&src_jar, &copied).unwrap();
    let stripped = strip_zip_entries_raw_copy(&copied, &["META-INF/mods.toml"])
        .expect("strip must succeed on readonly-copied JAR");
    assert!(stripped);

    let f = File::open(&copied).unwrap();
    let mut archive = ZipArchive::new(f).unwrap();
    assert!(archive.by_name("META-INF/mods.toml").is_err());
    assert!(archive.by_name("optifine/Patcher.class").is_ok());

    let mut perms = fs::metadata(&src_jar).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    let _ = fs::set_permissions(&src_jar, perms);
}
