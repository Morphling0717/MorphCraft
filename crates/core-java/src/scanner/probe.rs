use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use core_types::{AppError, AppResult};
use tracing::{debug, warn};

use super::binary_arch::detect_binary_arch;
use super::discovery::derive_javaw_path;
use super::{JavaArch, JavaRuntimeInfo};

/// Async wrapper offloading `probe_java_executable` onto Tokio's blocking pool so child JVM
/// startup or synchronous filesystem probes never block Tokio async worker threads.
pub async fn probe_java_executable_async(
    java_exe: &Path,
    is_managed: bool,
) -> AppResult<Option<JavaRuntimeInfo>> {
    let path = java_exe.to_path_buf();
    tokio::task::spawn_blocking(move || probe_java_executable(&path, is_managed))
        .await
        .map_err(|e| AppError::Internal(format!("Java 探测线程异常: {e}")))
}

/// Probes a Java executable statically via `<java_home>/release` + PE/ELF/Mach-O binary header,
/// falling back to `-XshowSettings:properties -version` / `-version` only when the `release` file is absent.
pub fn probe_java_executable(java_exe: &Path, is_managed: bool) -> Option<JavaRuntimeInfo> {
    if !java_exe.is_file() {
        return None;
    }
    let java_home = java_exe.parent()?.parent()?;
    let release_file = java_home.join("release");

    let binary_arch = detect_binary_arch(java_exe);

    if let Ok(content) = fs::read_to_string(&release_file)
        && let Some((version, vendor, rel_arch)) = parse_release_file(&content)
        && let Some(major) = parse_java_major(&version)
    {
        let arch = binary_arch
            .or_else(|| rel_arch.as_deref().map(JavaArch::from_arch_str))
            .unwrap_or_else(JavaArch::host_arch);
        return Some(JavaRuntimeInfo {
            executable_path: dunce::simplified(java_exe).to_string_lossy().to_string(),
            javaw_path: derive_javaw_path(java_exe),
            java_version: version,
            major_version: major,
            arch,
            vendor,
            is_managed,
        });
    }

    // If user pointed to Windows `javaw.exe`, run sibling `java.exe` since `javaw.exe`
    // has no console stdout/stderr stream.
    let cli_probe_exe = if cfg!(target_os = "windows")
        && java_exe
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("javaw.exe"))
        && java_exe.with_file_name("java.exe").is_file()
    {
        java_exe.with_file_name("java.exe")
    } else {
        java_exe.to_path_buf()
    };

    // Subprocess fallback only for legacy JREs missing a `release` file (3s hard timeout)
    let mut cmd = Command::new(&cli_probe_exe);
    cmd.args(["-XshowSettings:properties", "-version"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let combined = run_java_version_bounded(cmd, &cli_probe_exe, Duration::from_secs(3))?;
    let (prop_ver, vendor, prop_arch) = parse_show_settings_properties(&combined);
    let version = prop_ver.or_else(|| extract_version_from_cli_output(&combined))?;
    let major = parse_java_major(&version)?;
    let arch = binary_arch
        .or_else(|| prop_arch.as_deref().map(JavaArch::from_arch_str))
        .unwrap_or_else(|| {
            if combined.to_ascii_lowercase().contains("64-bit") {
                JavaArch::host_arch()
            } else {
                JavaArch::X86
            }
        });
    debug!(path = %java_exe.display(), %version, major, ?arch, "Probed Java via CLI fallback");

    Some(JavaRuntimeInfo {
        executable_path: dunce::simplified(java_exe).to_string_lossy().to_string(),
        javaw_path: derive_javaw_path(java_exe),
        java_version: version,
        major_version: major,
        arch,
        vendor,
        is_managed,
    })
}

pub fn run_java_version_bounded(
    mut cmd: Command,
    java_exe: &Path,
    timeout: Duration,
) -> Option<String> {
    let mut child = cmd.spawn().ok()?;
    let stdout_handle = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    warn!(
                        path = %java_exe.display(),
                        "Java probe exceeded {}ms timeout; killing hung subprocess",
                        timeout.as_millis()
                    );
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }

    let stdout_bytes = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    Some(format!(
        "{}\n{}",
        String::from_utf8_lossy(&stdout_bytes),
        String::from_utf8_lossy(&stderr_bytes)
    ))
}

pub fn parse_release_file(content: &str) -> Option<(String, Option<String>, Option<String>)> {
    let mut version = None;
    let mut vendor = None;
    let mut arch = None;
    for line in content.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let val = v.trim().trim_matches('"').to_string();
        if val.is_empty() {
            continue;
        }
        match k.trim() {
            "JAVA_VERSION" => version = Some(val),
            "IMPLEMENTOR" => vendor = Some(val),
            "OS_ARCH" => arch = Some(val),
            _ => {}
        }
    }
    Some((version?, vendor, arch))
}

fn parse_show_settings_properties(
    output: &str,
) -> (Option<String>, Option<String>, Option<String>) {
    let mut version = None;
    let mut vendor = None;
    let mut arch = None;
    for line in output.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let val = v.trim();
        if val.is_empty() {
            continue;
        }
        match k.trim() {
            "java.version" => version = Some(val.to_string()),
            "java.vendor" => vendor = Some(val.to_string()),
            "os.arch" => arch = Some(val.to_string()),
            _ => {}
        }
    }
    (version, vendor, arch)
}

/// Parses Java major version from strings like `1.8.0_412`, `17.0.12`, `21.0.5+11`, `25-ea`.
pub fn parse_java_major(raw: &str) -> Option<u32> {
    let clean = raw.trim().trim_matches('"');
    let mut parts = clean.split(['.', '_', '-', '+']);
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 {
        parts.next()?.parse().ok()
    } else {
        Some(first)
    }
}

fn extract_version_from_cli_output(output: &str) -> Option<String> {
    for line in output.lines() {
        if let Some(start) = line.find('"')
            && let Some(end) = line[start + 1..].find('"')
        {
            let candidate = &line[start + 1..start + 1 + end];
            if parse_java_major(candidate).is_some() {
                return Some(candidate.to_string());
            }
        }
    }
    None
}
