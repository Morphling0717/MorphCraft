use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Derives `javaw.exe` next to `java.exe` on Windows (returns the same path on Unix).
pub fn derive_javaw_path(java_exe: &Path) -> String {
    let clean = dunce::simplified(java_exe);
    #[cfg(target_os = "windows")]
    {
        if clean
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("java.exe"))
        {
            let javaw = clean.with_file_name("javaw.exe");
            if javaw.is_file() {
                return dunce::simplified(&javaw).to_string_lossy().to_string();
            }
        }
    }
    clean.to_string_lossy().to_string()
}

pub(super) fn collect_candidate_java_executables(
    managed_runtimes_dir: &Path,
) -> Vec<(PathBuf, bool)> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<(PathBuf, bool)> = Vec::new();

    let mut push_if_valid = |path: PathBuf, is_managed: bool| {
        // Check blacklist BEFORE canonicalize so macOS `/usr/bin/java` symlink is blocked
        // before resolving into Apple's JavaVM stub!
        if is_blacklisted_java_path(&path) || !path.is_file() {
            return;
        }
        let canon = dunce::canonicalize(&path).unwrap_or(path);
        if is_blacklisted_java_path(&canon) {
            return;
        }
        let key = if cfg!(target_os = "windows") {
            canon.to_string_lossy().to_ascii_lowercase()
        } else {
            canon.to_string_lossy().to_string()
        };
        if seen.insert(key) {
            out.push((canon, is_managed));
        }
    };

    let exe_name = if cfg!(target_os = "windows") {
        "java.exe"
    } else {
        "java"
    };

    // 1. Managed MorphCraft runtimes (highest priority; skip `.staging-*` & incomplete dirs)
    if managed_runtimes_dir.is_dir() {
        for exe in find_java_bins_bounded(managed_runtimes_dir, exe_name, 5, true) {
            push_if_valid(exe, true);
        }
    }

    // 2. JAVA_HOME & PATH
    if let Some(java_home) = std::env::var_os("JAVA_HOME") {
        push_if_valid(PathBuf::from(java_home).join("bin").join(exe_name), false);
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            push_if_valid(dir.join(exe_name), false);
        }
    }

    // 3. Platform-specific well-known install directories & Windows Registry
    #[cfg(target_os = "windows")]
    {
        for root in collect_windows_registry_java_homes() {
            push_if_valid(root.join("bin").join(exe_name), false);
        }
        let mut search_roots: Vec<(PathBuf, usize)> = Vec::new();
        for env_key in [
            "ProgramFiles",
            "ProgramFiles(x86)",
            "LOCALAPPDATA",
            "APPDATA",
        ] {
            if let Some(base) = std::env::var_os(env_key) {
                let b = PathBuf::from(base);
                search_roots.push((b.join("Java"), 4));
                search_roots.push((b.join("Eclipse Adoptium"), 4));
                search_roots.push((b.join("AdoptOpenJDK"), 4));
                search_roots.push((b.join("Zulu"), 4));
                search_roots.push((b.join("BellSoft"), 4));
                search_roots.push((b.join("Microsoft"), 4));
                search_roots.push((b.join("Amazon Corretto"), 4));
                search_roots.push((b.join(".minecraft").join("runtime"), 5));
                // Microsoft Store Minecraft Launcher runtime sits at depth 6 under LocalCache\Local\runtime\...
                search_roots.push((
                    b.join("Packages")
                        .join("Microsoft.4297127D64EC6_8wekyb3d8bbwe"),
                    7,
                ));
            }
        }
        for (root, max_depth) in search_roots {
            if root.is_dir() {
                for exe in find_java_bins_bounded(&root, exe_name, max_depth, false) {
                    push_if_valid(exe, false);
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        for root in [
            PathBuf::from("/Library/Java/JavaVirtualMachines"),
            PathBuf::from("/System/Library/Java/JavaVirtualMachines"),
            PathBuf::from("/opt/homebrew/opt"),
            PathBuf::from("/usr/local/opt"),
        ] {
            if root.is_dir() {
                for exe in find_java_bins_bounded(&root, exe_name, 5, false) {
                    push_if_valid(exe, false);
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        for root in [
            PathBuf::from("/usr/lib/jvm"),
            PathBuf::from("/usr/java"),
            PathBuf::from("/opt/java"),
        ] {
            if root.is_dir() {
                for exe in find_java_bins_bounded(&root, exe_name, 4, false) {
                    push_if_valid(exe, false);
                }
            }
        }
    }

    out
}

fn is_managed_runtime_complete(managed_root: &Path, java_home: &Path) -> bool {
    // Walk ancestors up to `managed_root` looking for `.morphcraft-complete`
    let mut cur = Some(java_home);
    while let Some(dir) = cur {
        if dir
            .join(crate::provisioner::MANAGED_RUNTIME_COMPLETE_MARKER)
            .is_file()
        {
            return true;
        }
        if dir == managed_root {
            break;
        }
        cur = dir.parent();
    }
    // Backwards-compatibility fallback for valid pre-marker managed runtimes:
    // require core JDK/JRE stdlib archive (`lib/modules`, `lib/rt.jar`, or `jre/lib/rt.jar`).
    java_home.join("lib").join("modules").is_file()
        || java_home.join("lib").join("rt.jar").is_file()
        || java_home.join("jre").join("lib").join("rt.jar").is_file()
}

pub fn find_java_bins_bounded(
    root: &Path,
    exe_name: &str,
    max_depth: usize,
    managed_mode: bool,
) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let canon = dunce::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if !visited.insert(canon) {
            continue;
        }
        let direct = dir.join("bin").join(exe_name);
        if direct.is_file() {
            if !managed_mode || is_managed_runtime_complete(root, &dir) {
                found.push(direct);
            }
            continue;
        }
        if depth >= max_depth {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if managed_mode && name.to_string_lossy().starts_with('.') {
                // Skip hidden `.staging-*` / `.replacing-*` incomplete provisioning directories!
                continue;
            }
            let path = entry.path();
            // Follow symlinked JDK directories (e.g. Homebrew `/opt/homebrew/opt/openjdk`, `/usr/lib/jvm`)
            // safely using the `visited` canonical cycle guard above.
            if path.is_dir() {
                stack.push((path, depth + 1));
            }
        }
    }
    found
}

/// Filters out broken Oracle javapath shims, WindowsApps aliases, Windows System32 stubs,
/// macOS `/usr/bin/java` popup stub, IKVM, and WSL paths.
pub fn is_blacklisted_java_path(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if lower.contains("oracle\\java\\javapath")
        || lower.contains("common files\\oracle\\java\\javapath")
        || lower.contains("microsoft\\windowsapps\\")
        || lower.contains("\\windows\\system32\\java.exe")
        || lower.contains("\\windows\\syswow64\\java.exe")
        || lower == "/usr/bin/java"
        || lower.contains("/system/library/frameworks/javavm.framework/")
        || lower.starts_with("\\\\wsl")
    {
        return true;
    }
    if let Some(bin_dir) = path.parent()
        && bin_dir.join("ikvm.properties").exists()
    {
        return true;
    }
    false
}

#[cfg(target_os = "windows")]
fn collect_windows_registry_java_homes() -> Vec<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;

    let mut homes = Vec::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let subkeys = [
        r"SOFTWARE\JavaSoft\Java Runtime Environment",
        r"SOFTWARE\JavaSoft\Java Development Kit",
        r"SOFTWARE\JavaSoft\JDK",
        r"SOFTWARE\JavaSoft\JRE",
        r"SOFTWARE\Eclipse Adoptium\JDK",
        r"SOFTWARE\Eclipse Adoptium\JRE",
        r"SOFTWARE\Azul Systems\Zulu",
        r"SOFTWARE\BellSoft\Liberica",
        r"SOFTWARE\Microsoft\JDK",
        r"SOFTWARE\WOW6432Node\JavaSoft\Java Runtime Environment",
        r"SOFTWARE\WOW6432Node\JavaSoft\Java Development Kit",
    ];

    for base_path in subkeys {
        let Ok(base) = hklm.open_subkey(base_path) else {
            continue;
        };
        for ver_name in base.enum_keys().flatten() {
            let Ok(ver_key) = base.open_subkey(&ver_name) else {
                continue;
            };
            for value_name in ["JavaHome", "InstallationPath", "Path"] {
                if let Ok(home) = ver_key.get_value::<String, _>(value_name)
                    && !home.trim().is_empty()
                {
                    homes.push(PathBuf::from(home));
                }
            }
            if let Ok(msi) = ver_key.open_subkey("hotspot\\MSI")
                && let Ok(home) = msi.get_value::<String, _>("Path")
            {
                homes.push(PathBuf::from(home));
            }
        }
    }
    homes
}
