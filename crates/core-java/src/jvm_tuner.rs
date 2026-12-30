use serde::{Deserialize, Serialize};
use specta::Type;
use sysinfo::{MemoryRefreshKind, RefreshKind, System};

use crate::scanner::JavaArch;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SystemMemoryRecommendation {
    pub total_ram_mb: u32,
    pub available_ram_mb: u32,
    pub recommended_max_mb: u32,
    pub pagefile_disabled_warning: bool,
}

/// Three-slope dynamic physical memory allocation formula verified from HMCL ergonomics:
/// - 32-bit JVM: locked to `[256, 768] MiB` (prevents 2 GiB VA space native OOM)
/// - 64-bit JVM: `U = max(max(avail, total/16) - 256, 0)`
///   * `<= 8 GiB`: `0.8 * U`
///   * `8..=16 GiB`: `6.4 GiB + 0.4 * (U - 8 GiB)`
///   * `> 16 GiB`: `9.6 GiB + 0.2 * (U - 16 GiB)`
///
/// Clamped to `[512 MiB, 24 GiB]` and aligned to `1 MiB`.
pub fn compute_auto_max_memory_mb(total_ram_mb: u64, avail_ram_mb: u64, arch: JavaArch) -> u32 {
    if !arch.is_64bit() {
        let raw = (avail_ram_mb.saturating_mul(60) / 100).clamp(256, 768);
        return raw as u32;
    }

    let floor_avail = total_ram_mb / 16;
    let usable = avail_ram_mb.max(floor_avail).saturating_sub(256) as f64;
    const GIB_8: f64 = 8.0 * 1024.0;
    const GIB_16: f64 = 16.0 * 1024.0;

    let recommended = if usable <= GIB_8 {
        0.8 * usable
    } else if usable <= GIB_16 {
        0.8 * GIB_8 + 0.4 * (usable - GIB_8)
    } else {
        0.8 * GIB_8 + 0.4 * (GIB_16 - GIB_8) + 0.2 * (usable - GIB_16)
    };

    let clamped = recommended.clamp(512.0, 24.0 * 1024.0) as u64;
    // Align cleanly to 16 MiB chunks for JVM ergonomics
    let aligned = (clamped / 16) * 16;
    aligned.max(512) as u32
}

pub fn probe_system_memory(arch: JavaArch) -> SystemMemoryRecommendation {
    let sys = System::new_with_specifics(
        RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
    );
    let total_mb = sys.total_memory() / (1024 * 1024);
    let avail_mb = sys.available_memory() / (1024 * 1024);
    let recommended = compute_auto_max_memory_mb(total_mb, avail_mb, arch);

    SystemMemoryRecommendation {
        total_ram_mb: total_mb.min(u64::from(u32::MAX)) as u32,
        available_ram_mb: avail_mb.min(u64::from(u32::MAX)) as u32,
        recommended_max_mb: recommended,
        pagefile_disabled_warning: is_windows_pagefile_disabled(),
    }
}

/// Checks Windows `PagingFiles` registry key to warn players who disabled virtual memory
/// (causing native `errno=1455` crashes even when physical RAM appears free).
#[cfg(target_os = "windows")]
pub fn is_windows_pagefile_disabled() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let Ok(key) =
        hklm.open_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management")
    else {
        return false;
    };
    match key.get_value::<Vec<String>, _>("PagingFiles") {
        Ok(entries) => entries.iter().all(|s| s.trim().is_empty()),
        Err(_) => false,
    }
}

#[cfg(not(target_os = "windows"))]
pub fn is_windows_pagefile_disabled() -> bool {
    false
}

/// Generates tuned JVM arguments across Java 8..=25+.
pub fn generate_tuned_jvm_args(
    java_major: u32,
    arch: JavaArch,
    max_mb: u32,
    total_ram_mb: u32,
    gc_preset: &str,
) -> Vec<String> {
    generate_tuned_jvm_args_with_vendor(java_major, arch, max_mb, total_ram_mb, gc_preset, None)
}

/// Generates tuned JVM arguments across Java 8..=25+ honoring `gc_preset`
/// (`auto`, `g1gc`/`g1gc_tuned`, `zgc`/`zgc_gen`, `shenandoah`, `none`) and JVM vendor
/// (e.g. Oracle JDK omits Shenandoah GC).
pub fn generate_tuned_jvm_args_with_vendor(
    java_major: u32,
    arch: JavaArch,
    max_mb: u32,
    total_ram_mb: u32,
    gc_preset: &str,
    vendor: Option<&str>,
) -> Vec<String> {
    let mut args = Vec::with_capacity(24);
    let effective_max = max_mb.max(128);
    let min_mb = effective_max.min(512);

    args.push(format!("-Xms{min_mb}m"));
    args.push(format!("-Xmx{effective_max}m"));

    if !arch.is_64bit() {
        // 32-bit JVM default 320KB stack easily overflows 1.13+ DFU
        args.push("-Xss1m".to_string());
    }

    let preset = gc_preset.trim().to_ascii_lowercase();
    let is_oracle = vendor.is_some_and(|v| {
        let lower = v.to_ascii_lowercase();
        lower.contains("oracle") && !lower.contains("openjdk")
    });

    // Cross-JDK (8..=25+) & 32/64-bit GC tuning matrix
    match preset.as_str() {
        "none" => {
            // Emit zero collector flags so custom `extra_jvm_args` never hit
            // `Multiple garbage collectors selected`!
        }
        "zgc" | "zgc_gen" if arch.is_64bit() && java_major >= 17 => {
            args.push("-XX:+UseZGC".to_string());
            // `-XX:+ZGenerational` was introduced in JDK 21 (JEP 439), defaulted in JDK 23 (JEP 474),
            // obsoleted in JDK 24 and removed in JDK 25 (JEP 490) — strictly gate to 21..=22!
            if (21..=22).contains(&java_major) {
                args.push("-XX:+ZGenerational".to_string());
            }
        }
        "shenandoah" if arch.is_64bit() && java_major >= 12 && !is_oracle => {
            if java_major < 15 {
                args.push("-XX:+UnlockExperimentalVMOptions".to_string());
            }
            args.push("-XX:+UseShenandoahGC".to_string());
        }
        _ => {
            // Tuned G1GC for `auto`, `g1gc`, `g1gc_tuned`, and safe fallback for unsupported ZGC/Shenandoah JVMs
            args.push("-XX:+UseG1GC".to_string());
            args.push("-XX:+UnlockExperimentalVMOptions".to_string());
            args.push("-XX:G1NewSizePercent=20".to_string());
            args.push("-XX:G1ReservePercent=20".to_string());
            args.push("-XX:MaxGCPauseMillis=50".to_string());
            // Only apply 32 MiB G1 regions on 64-bit heaps >= 4 GiB (avoids small-heap humongous waste)
            if arch.is_64bit() && effective_max >= 4096 {
                args.push("-XX:G1HeapRegionSize=32M".to_string());
            }
        }
    }

    // C2 JIT huge-method optimization (cures Mixin-woven method FPS drops on 64-bit > 4GB RAM)
    if arch.is_64bit() && total_ram_mb > 4096 {
        args.push("-XX:-DontCompileHugeMethods".to_string());
        args.push("-XX:ReservedCodeCacheSize=400M".to_string());
    }

    // Disable `%TEMP%\hsperfdata` shared-memory writes (prevents Windows Defender scan stutters)
    args.push("-XX:+PerfDisableSharedMem".to_string());

    // Log4j2 CVE-2021-44228 defense-in-depth
    args.push("-Dlog4j2.formatMsgNoLookups=true".to_string());

    // Standard UTF-8 console & file encoding across Java 8..=18 vs 19+
    args.push("-Dfile.encoding=UTF-8".to_string());
    if java_major >= 19 {
        args.push("-Dstdout.encoding=UTF-8".to_string());
        args.push("-Dstderr.encoding=UTF-8".to_string());
    }

    // Windows Intel iGPU driver game optimization whitelist (MCL-767)
    #[cfg(target_os = "windows")]
    {
        args.push(
            "-XX:HeapDumpPath=MojangTricksIntelDriversForPerformance_javaw.exe_minecraft.exe.heapdump"
                .to_string(),
        );
    }

    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_slope_memory_allocation_respects_32bit_and_64bit_bounds() {
        // 32-bit strictly clamped <= 768 MiB
        assert!(compute_auto_max_memory_mb(16384, 12000, JavaArch::X86) <= 768);
        assert!(compute_auto_max_memory_mb(1024, 200, JavaArch::X86) >= 256);

        // 16 GiB RAM machine with ~10 GiB free -> ~7.0 GiB (6.4G + 0.4*(10-8-0.25)G)
        let m16 = compute_auto_max_memory_mb(16384, 10240, JavaArch::X86_64);
        assert!((6500..=7600).contains(&m16), "got {m16} MiB");

        // 64 GiB RAM machine -> clamped cleanly <= 24 GiB
        let m64 = compute_auto_max_memory_mb(65536, 50000, JavaArch::X86_64);
        assert!(m64 <= 24 * 1024);
    }

    #[test]
    fn gc_preset_matrix_respects_jdk8_to_jdk25_arch_and_none_contract() {
        // `none` emits ZERO GC flags so user custom GC args never conflict
        let none_args = generate_tuned_jvm_args(21, JavaArch::X86_64, 4096, 16384, "none");
        assert!(!none_args.iter().any(|a| a.contains("UseG1GC")
            || a.contains("UseZGC")
            || a.contains("UseShenandoahGC")));

        // `zgc`: Java 17 -> UseZGC ONLY (no ZGenerational); Java 21 -> UseZGC + ZGenerational;
        // Java 24/25 -> UseZGC ONLY (JEP 490 removed ZGenerational); Java 8 / 32-bit -> G1GC fallback
        let zgc_17 = generate_tuned_jvm_args(17, JavaArch::X86_64, 4096, 16384, "zgc");
        assert!(zgc_17.contains(&"-XX:+UseZGC".to_string()));
        assert!(!zgc_17.contains(&"-XX:+ZGenerational".to_string()));

        let zgc_21 = generate_tuned_jvm_args(21, JavaArch::X86_64, 4096, 16384, "zgc");
        assert!(zgc_21.contains(&"-XX:+UseZGC".to_string()));
        assert!(zgc_21.contains(&"-XX:+ZGenerational".to_string()));

        let zgc_25 = generate_tuned_jvm_args(25, JavaArch::X86_64, 4096, 16384, "zgc");
        assert!(zgc_25.contains(&"-XX:+UseZGC".to_string()));
        assert!(!zgc_25.contains(&"-XX:+ZGenerational".to_string()));

        let zgc_8 = generate_tuned_jvm_args(8, JavaArch::X86_64, 4096, 16384, "zgc");
        assert!(zgc_8.contains(&"-XX:+UseG1GC".to_string()));
        let zgc_32 = generate_tuned_jvm_args(21, JavaArch::X86, 768, 8192, "zgc");
        assert!(zgc_32.contains(&"-XX:+UseG1GC".to_string()));

        // `shenandoah`: OpenJDK 17 -> UseShenandoahGC; Oracle JDK -> safe G1GC fallback
        let shen_temurin = generate_tuned_jvm_args_with_vendor(
            17,
            JavaArch::X86_64,
            4096,
            16384,
            "shenandoah",
            Some("Eclipse Adoptium"),
        );
        assert!(shen_temurin.contains(&"-XX:+UseShenandoahGC".to_string()));
        let shen_oracle = generate_tuned_jvm_args_with_vendor(
            17,
            JavaArch::X86_64,
            4096,
            16384,
            "shenandoah",
            Some("Oracle Corporation"),
        );
        assert!(shen_oracle.contains(&"-XX:+UseG1GC".to_string()));
        assert!(!shen_oracle.contains(&"-XX:+UseShenandoahGC".to_string()));
    }
}
