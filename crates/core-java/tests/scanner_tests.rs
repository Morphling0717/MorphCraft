use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use core_java::provisioner::{MANAGED_RUNTIME_COMPLETE_MARKER, required_java_major};
use core_java::scanner::{
    JavaArch, detect_binary_arch, find_java_bins_bounded, is_blacklisted_java_path,
    parse_java_major, parse_release_file, run_java_version_bounded,
};

#[test]
fn bounded_java_version_probe_kills_hung_subprocess_quickly() {
    let mut cmd = if cfg!(target_os = "windows") {
        let mut c = Command::new("cmd");
        c.args(["/C", "ping", "-n", "15", "127.0.0.1"]);
        c
    } else {
        let mut c = Command::new("sleep");
        c.arg("15");
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let started = Instant::now();
    let out = run_java_version_bounded(cmd, Path::new("hung-java"), Duration::from_millis(250));
    assert!(out.is_none());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "hung probe took {:?}, expected fast kill",
        started.elapsed()
    );
}

#[test]
fn parses_legacy_and_modern_java_versions_and_release_files() {
    assert_eq!(parse_java_major("1.8.0_412"), Some(8));
    assert_eq!(parse_java_major("17.0.12"), Some(17));
    assert_eq!(parse_java_major("21.0.5+11"), Some(21));
    assert_eq!(parse_java_major("25-ea"), Some(25));

    let sample = r#"
IMPLEMENTOR="Eclipse Adoptium"
JAVA_VERSION="21.0.5"
OS_ARCH="amd64"
"#;
    let (v, vendor, arch) = parse_release_file(sample).expect("parse");
    assert_eq!(v, "21.0.5");
    assert_eq!(vendor.as_deref(), Some("Eclipse Adoptium"));
    assert_eq!(arch.as_deref(), Some("amd64"));
}

#[test]
fn detects_pe_headers_for_x64_arm64_and_x86() {
    let dir = tempfile::tempdir().expect("tempdir");
    for (name, machine, expected) in [
        ("x64.exe", 0x8664u16, JavaArch::X86_64),
        ("arm64.exe", 0xAA64u16, JavaArch::Aarch64),
        ("x86.exe", 0x014Cu16, JavaArch::X86),
    ] {
        let p = dir.path().join(name);
        let mut buf = vec![0u8; 128];
        buf[0] = b'M';
        buf[1] = b'Z';
        buf[60..64].copy_from_slice(&64u32.to_le_bytes());
        buf[64..68].copy_from_slice(b"PE\0\0");
        buf[68..70].copy_from_slice(&machine.to_le_bytes());
        fs::write(&p, &buf).expect("write pe");
        assert_eq!(detect_binary_arch(&p), Some(expected));
    }
}

#[test]
fn incomplete_staged_runtime_is_ignored_by_scanner_and_legacy_snapshots_pick_java8() {
    let dir = tempfile::tempdir().expect("tempdir");
    let exe_name = if cfg!(target_os = "windows") {
        "java.exe"
    } else {
        "java"
    };

    // 1. Interrupted `.staging-21-partial` directory with bin/java must be ignored!
    let staged = dir.path().join(".staging-21-partial").join("bin");
    fs::create_dir_all(&staged).expect("mkdir staged");
    fs::write(staged.join(exe_name), b"stub").expect("write staged java");

    // 2. Crashed in-place directory without `.morphcraft-complete` or `lib/modules` must be ignored!
    let partial = dir.path().join("mojang-partial").join("bin");
    fs::create_dir_all(&partial).expect("mkdir partial");
    fs::write(partial.join(exe_name), b"stub").expect("write partial java");

    // 3. Complete managed runtime with `.morphcraft-complete` MUST be discovered!
    let complete_root = dir.path().join("temurin-21-x64");
    fs::create_dir_all(complete_root.join("bin")).expect("mkdir complete");
    fs::write(complete_root.join("bin").join(exe_name), b"stub").expect("write complete java");
    fs::write(complete_root.join(MANAGED_RUNTIME_COMPLETE_MARKER), b"ok").expect("write marker");

    let found = find_java_bins_bounded(dir.path(), exe_name, 5, true);
    assert_eq!(found.len(), 1);
    assert!(found[0].starts_with(&complete_root));

    // 4. Legacy & snapshot Minecraft version -> Java major inference
    assert_eq!(required_java_major("rd-132211", None), 8);
    assert_eq!(required_java_major("c0.30_01c", None), 8);
    assert_eq!(required_java_major("a1.2.6", None), 8);
    assert_eq!(required_java_major("b1.7.3", None), 8);
    assert_eq!(required_java_major("13w36a", None), 8);
    assert_eq!(required_java_major("20w51a", None), 8);
    assert_eq!(required_java_major("21w19a", None), 16);
    assert_eq!(required_java_major("21w37a", None), 17);
    assert_eq!(required_java_major("24w13a", None), 17);
    assert_eq!(required_java_major("24w14a", None), 21);
    assert_eq!(required_java_major("26.1", None), 25);

    // 5. Arch string variants & macOS Universal Fat Mach-O detection
    assert_eq!(JavaArch::from_arch_str("x86_32"), JavaArch::X86);
    assert_eq!(JavaArch::from_arch_str("x32"), JavaArch::X86);
    let fat_path = dir.path().join("universal_java");
    let mut fat = vec![0u8; 8 + 20 * 2];
    fat[0..4].copy_from_slice(&0xCAFE_BABEu32.to_be_bytes());
    fat[4..8].copy_from_slice(&2u32.to_be_bytes());
    fat[8..12].copy_from_slice(&0x0100_000Cu32.to_be_bytes()); // arm64
    fat[28..32].copy_from_slice(&0x0100_0007u32.to_be_bytes()); // x86_64
    fs::write(&fat_path, &fat).expect("write universal");
    assert!(detect_binary_arch(&fat_path).is_some());
}

#[test]
fn is_blacklisted_java_path_blocks_macos_usr_bin_java_and_javavm_framework() {
    assert!(is_blacklisted_java_path(Path::new("/usr/bin/java")));
    assert!(is_blacklisted_java_path(Path::new(
        "/System/Library/Frameworks/JavaVM.framework/Versions/A/Commands/java"
    )));
    assert!(!is_blacklisted_java_path(Path::new(
        "/Library/Java/JavaVirtualMachines/temurin-21.jdk/Contents/Home/bin/java"
    )));
}
