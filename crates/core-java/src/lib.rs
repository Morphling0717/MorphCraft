//! `core-java`: Static local Java runtime discovery, domestic managed runtime provisioning,
//! three-slope JVM memory/GC tuning, and unprivileged Windows dGPU binding.

pub mod gpu_windows;
pub mod jvm_tuner;
pub mod provisioner;
pub mod scanner;

pub use gpu_windows::{
    VIRTUAL_DISPLAY_BLACKLIST, ensure_windows_high_performance_gpu, is_virtual_display_adapter,
    normalize_windows_gpu_reg_key,
};
pub use jvm_tuner::{
    SystemMemoryRecommendation, compute_auto_max_memory_mb, generate_tuned_jvm_args,
    generate_tuned_jvm_args_with_vendor, is_windows_pagefile_disabled, probe_system_memory,
};
pub use provisioner::{
    ensure_java_runtime, required_java_major, safe_join_under, select_best_java,
    try_select_warm_cached_java,
};
pub use scanner::{
    JavaArch, JavaRuntimeInfo, derive_javaw_path, detect_binary_arch, invalidate_java_scan_cache,
    is_blacklisted_java_path, parse_java_major, probe_java_executable, scan_java_runtimes,
    scan_java_runtimes_opts,
};
