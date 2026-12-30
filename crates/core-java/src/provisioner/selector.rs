use std::path::{Component, Path, PathBuf};

use core_types::{AppError, AppResult};

use crate::scanner::{JavaArch, JavaRuntimeInfo};

/// Infers required Java major version for a given Minecraft version when `javaVersion` is omitted.
/// Handles Classic/Alpha/Beta (`rd-*`, `c0.*`, `in-*`, `inf-*`, `a1.*`, `b1.*`), weekly snapshots
/// (`YYwWWx` including April Fools), modern `1.x.y`, and `26.x+` (Java 25).
pub fn required_java_major(mc_version: &str, declared_major: Option<u32>) -> u32 {
    if let Some(m) = declared_major {
        return m;
    }
    let clean = mc_version.trim();
    let lower = clean.to_ascii_lowercase();

    // Legacy pre-release eras: Pre-Classic, Classic, Indev, Infdev, Alpha, Beta, 3D Shareware
    if lower.starts_with("rd-")
        || lower.starts_with("c0.")
        || lower.starts_with("in-")
        || lower.starts_with("inf-")
        || lower.starts_with("a1.")
        || lower.starts_with("b1.")
        || lower.starts_with("0.")
        || lower.contains("shareware")
    {
        return 8;
    }

    // Weekly snapshots `YYwWW...` (e.g. `13w36a`, `20w51a`, `21w19a`, `24w14potato`)
    if let Some((yy_str, rest)) = lower.split_once('w')
        && yy_str.len() == 2
        && let Ok(yy) = yy_str.parse::<u32>()
    {
        let ww_digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(ww) = ww_digits.parse::<u32>() {
            return if yy <= 20 || (yy == 21 && ww <= 18) {
                8
            } else if yy == 21 && ww <= 36 {
                16
            } else if yy <= 23 || (yy == 24 && ww <= 13) {
                17
            } else if yy <= 25 {
                21
            } else {
                25
            };
        }
    }

    let mut nums = clean.split(['.', '-', '_']);
    let first: u32 = match nums.next().and_then(|s| s.parse().ok()) {
        Some(v) => v,
        None => return 8,
    };
    if first >= 26 {
        return 25;
    }
    let minor: u32 = nums.next().and_then(|s| s.parse().ok()).unwrap_or(21);
    let patch: u32 = nums.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    if minor <= 16 {
        8
    } else if minor <= 19 || (minor == 20 && patch <= 4) {
        17
    } else {
        21
    }
}

pub(crate) fn target_arch_for_java(host_arch: JavaArch, required_major: u32) -> JavaArch {
    if cfg!(target_os = "windows") && host_arch == JavaArch::Aarch64 && required_major < 17 {
        JavaArch::X86_64
    } else {
        host_arch
    }
}

/// Selects the best installed Java runtime matching `required_major` and host architecture.
/// On Windows ARM64, prefers `x86_64` emulation for `Java < 17`.
pub fn select_best_java(
    runtimes: &[JavaRuntimeInfo],
    required_major: u32,
    host_arch: JavaArch,
) -> Option<&JavaRuntimeInfo> {
    let target_arch = target_arch_for_java(host_arch, required_major);

    // Compatible majors: exact match first; Java 16 accepts 17; modern versions accept exact LTS
    let compatible = |r: &JavaRuntimeInfo| -> bool {
        if required_major == 8 {
            r.major_version == 8
        } else if required_major == 16 {
            r.major_version == 16 || r.major_version == 17
        } else {
            r.major_version == required_major
        }
    };

    runtimes.iter().filter(|r| compatible(r)).max_by_key(|r| {
        let exact_major = u8::from(r.major_version == required_major);
        let exact_arch = u8::from(r.arch == target_arch);
        let is_64 = u8::from(r.arch.is_64bit());
        let patch_num = parse_java_update_number(&r.java_version);
        // Strongly prefer modern Java 8 (>= 8u251) over Mojang's 2015 8u51 (`jre-legacy`) for Let's Encrypt & MixinBooter
        let modern_java8_ok = u8::from(required_major != 8 || patch_num >= 251);
        let managed = u8::from(r.is_managed);
        (
            exact_major,
            exact_arch,
            is_64,
            modern_java8_ok,
            patch_num,
            managed,
        )
    })
}

fn parse_java_update_number(ver: &str) -> u32 {
    if let Some((_, update)) = ver.split_once('_') {
        update
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(0)
    } else {
        ver.split(['.', '-', '+'])
            .nth(2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0)
    }
}

/// Strictly validates every archive/manifest relative path against Zip Slip traversal (`..`, drive prefixes, absolute roots).
pub fn safe_join_under(root: &Path, rel: &str) -> AppResult<PathBuf> {
    let normalized = rel.replace('\\', "/");
    let rel_path = Path::new(&normalized);
    let mut out = root.to_path_buf();

    for comp in rel_path.components() {
        match comp {
            Component::Normal(seg) => out.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::InvalidPath {
                    path: rel.to_string(),
                    reason: "检测到路径穿越或非法绝对路径，已拦截".to_string(),
                });
            }
        }
    }
    Ok(out)
}
