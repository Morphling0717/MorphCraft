// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 MorphCraft Contributors
// Knowledge base derived from PCLHelp (CC0-1.0) & HMCL CrashReportAnalyzer (GPL-3.0-or-later)

use core_types::SafeJsUint;
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CrashDomain {
    JavaRuntime,
    ModDependency,
    MixinBytecode,
    MemoryAndPageFile,
    GpuAndDriver,
    ConfigAndWorldData,
    CoreFilesAndLocks,
    AuthAndMultiplayer,
    UnknownFallback,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MissingModRequirement {
    pub mod_id: String,
    pub display_name: String,
    pub version_range_expr: String,
    pub requested_by_mod: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SuspectModFile {
    pub relative_path: String,
    pub mod_id: Option<String>,
    pub mod_name: Option<String>,
    pub origin: String,
    pub matched_via: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FilenameRenamePair {
    pub old_rel_path: String,
    pub new_rel_path: String,
}

/// 16-variant strongly typed actionable crash fixes exported via `tauri-specta` (strictly zero `bigint`).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "kind", content = "payload", rename_all = "camelCase")]
pub enum FixAction {
    /// Domain A: Switch to (or auto-download from domestic mirror) managed 64-bit Java of target major version.
    SwitchManagedJava {
        target_major: u32,
        require_64bit: bool,
        prefer_full_javafx: bool,
        auto_relaunch: bool,
    },
    /// Domain A / D: Strip offending or harmful flags from `extra_jvm_args`.
    SanitizeInvalidJvmArgs {
        offending_flags: Vec<String>,
        auto_relaunch: bool,
    },
    /// Domain B / C / H: Search & install missing required dependencies into read-only CAS via MCIM/Modrinth/CF.
    InstallMissingDependencies {
        requirements: Vec<MissingModRequirement>,
        auto_relaunch: bool,
    },
    /// Domain A / B: Upgrade primary loader component (`net.minecraftforge` / `net.neoforged` / `net.fabricmc.fabric-loader` / `org.quiltmc.quilt-loader`).
    UpgradeLoaderVersion {
        loader_uid: String,
        recommended_min_version: Option<String>,
        auto_relaunch: bool,
    },
    /// Domain B / C: Disable culprit / duplicate / wrong-loader mods (auto Time Machine snapshot first).
    DisableSuspectMods {
        targets: Vec<SuspectModFile>,
        create_snapshot_first: bool,
        auto_relaunch: bool,
    },
    /// Domain B: Replace OptiFine with modern high-FPS shader stack (`Sodium + Iris` or `Embeddium + Oculus`).
    ReplaceOptiFineWithModernShaderStack {
        optifine_paths_to_disable: Vec<String>,
        install_mods: Vec<String>,
        auto_relaunch: bool,
    },
    /// Domain B: Rename pure non-ASCII mod filenames (e.g. `mods/拔刀剑.jar`) to valid JPMS module identifiers.
    NormalizeNonAsciiModFilenames {
        rename_pairs: Vec<FilenameRenamePair>,
        auto_relaunch: bool,
    },
    /// Domain B: Safely quarantine directories extracted inside `mods/` by mistake.
    CleanExtractedModDirectories {
        offending_rel_dirs: Vec<String>,
        auto_relaunch: bool,
    },
    /// Domain C / F: Roll back to the latest healthy Time Machine snapshot (100% protects `saves/`).
    RollbackToLastSnapshot {
        snapshot_id: String,
        snapshot_reason: String,
        auto_relaunch: bool,
    },
    /// Domain D1: Safely increase `-Xmx` (or switch to adaptive memory) on true Java Heap OOM.
    IncreaseJvmHeapMemory {
        previous_mb: u32,
        recommended_mb: u32,
        auto_relaunch: bool,
    },
    /// Domain D2: Resolve Windows PageFile / Native Commit exhaustion (`errno=1455`) — NEVER raises `-Xmx`!
    ResolveNativePageFileExhaustion {
        safe_lower_xmx_mb: Option<u32>,
        open_windows_pagefile_dialog: bool,
    },
    /// Domain E1: Bind Windows `UserGpuPreferences` `GpuPreference=2;` for current `javaw.exe`.
    BindHighPerformanceGpu {
        javaw_abs_path: String,
        also_soft_disable_shader: bool,
        auto_relaunch: bool,
    },
    /// Domain E5 / D4: Soft-disable active shaderpack or clear active resourcepacks in config without deleting files.
    SoftResetRenderPacks {
        disable_shaderpack: bool,
        clear_resourcepacks: bool,
        auto_relaunch: bool,
    },
    /// Domain F1 / F2 / F3 / G5: Backup `.corrupted.<ts>.bak` and reset broken configs (including `saves/*/serverconfig/`!).
    ResetCorruptedConfigFiles {
        relative_paths: Vec<String>,
        scan_null_byte_tomls: bool,
        backup_old: bool,
        auto_relaunch: bool,
    },
    /// Domain F4: Validate `level.dat_old` GZIP magic and restore corrupted `saves/<world>/level.dat`.
    RestoreWorldLevelDatFromOld { world_folder_name: String },
    /// Domain G1 / G3 / G4 / H1 / H2: Comprehensive environment repair (libraries, ASCII natives, zombie javaw, token refresh, clock/guide).
    SystemEnvironmentRepair {
        verify_and_repair_libraries: bool,
        re_extract_ascii_natives: bool,
        kill_zombie_pids: Vec<u32>,
        silent_refresh_account_id: Option<String>,
        open_system_clock_sync: bool,
        open_external_guide_url: Option<String>,
        auto_relaunch: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AlternativeFixOption {
    pub label: String,
    pub action: FixAction,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosedIssue {
    pub rule_id: String,
    pub domain: CrashDomain,
    pub confidence: u8,
    pub title_zh: String,
    pub explanation_zh: String,
    pub evidence_snippet: String,
    pub primary_button_label: Option<String>,
    pub primary_fix: Option<FixAction>,
    pub alternative_fixes: Vec<AlternativeFixOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CrashDiagnosisReport {
    pub instance_id: String,
    pub instance_name: String,
    pub exit_code: i32,
    pub exit_code_hex: String,
    pub diagnosed_at_ms: SafeJsUint,
    pub crashed_before_window_ready: bool,
    pub issues: Vec<DiagnosedIssue>,
    pub fallback_suspect_keywords: Vec<String>,
    pub collected_sources: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FixExecutionResultDto {
    pub applied_summary: String,
    pub created_snapshot_id: Option<String>,
    pub should_relaunch: bool,
    pub details: Vec<String>,
}
