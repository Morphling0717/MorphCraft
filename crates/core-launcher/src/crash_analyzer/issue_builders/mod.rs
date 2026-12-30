mod gpu_world_and_auth;
mod java_and_memory;
mod mods_and_mixins;

use std::path::Path;

use core_db::{Database, InstanceRow};
use core_java::{JavaArch, probe_system_memory};

use crate::crash_analyzer::collector::format_exit_code_hex;
use crate::crash_analyzer::parsers::{
    fabric_tree::FabricResolutionFindings, forge_loader::ForgeLoaderFindings, hs_err::HsErrFindings,
};
use crate::crash_analyzer::types::{CrashDomain, DiagnosedIssue, FixAction};

pub(super) struct IssueBuildContext<'a> {
    pub(super) db: &'a Database,
    pub(super) instance: &'a InstanceRow,
    pub(super) game_dir: &'a Path,
    pub(super) javaw_path_used: Option<&'a str>,
    pub(super) current_xmx_mb: Option<u32>,
    pub(super) corpus: &'a str,
    pub(super) fabric: &'a FabricResolutionFindings,
    pub(super) forge: &'a ForgeLoaderFindings,
    pub(super) hs_err: &'a HsErrFindings,
}

pub(super) async fn build_diagnosed_issue_for_rule(
    rule_id: &str,
    domain: CrashDomain,
    confidence: u8,
    snippet: String,
    caps: Option<&regex::Captures<'_>>,
    ctx: &IssueBuildContext<'_>,
) -> Option<DiagnosedIssue> {
    if let Some(issue) = java_and_memory::try_build_java_or_memory_issue(
        rule_id, domain, confidence, &snippet, caps, ctx,
    ) {
        return Some(issue);
    }
    if let Some(issue) = mods_and_mixins::try_build_mod_or_mixin_issue(
        rule_id, domain, confidence, &snippet, caps, ctx,
    )
    .await
    {
        return Some(issue);
    }
    gpu_world_and_auth::try_build_gpu_world_or_auth_issue(
        rule_id, domain, confidence, snippet, caps, ctx,
    )
}

pub(super) fn diagnose_exit_code_hardware_prior(
    exit_code: i32,
    instance: &InstanceRow,
    current_xmx_mb: Option<u32>,
    hs_err: &HsErrFindings,
) -> Option<DiagnosedIssue> {
    match exit_code {
        -1073740791 => Some(DiagnosedIssue {
            rule_id: "E3_NVIDIA_DRIVER_0XC0000409_OR_NVOGLV64".to_string(),
            domain: CrashDomain::GpuAndDriver,
            confidence: 92,
            title_zh: "NVIDIA 显卡驱动崩溃（0xC0000409）".to_string(),
            explanation_zh:
                "通常由 NVIDIA 显卡驱动与光影冲突引起，可先尝试关闭光影，并更新显卡驱动。"
                    .to_string(),
            evidence_snippet: format!("Process exited with NTSTATUS 0xC0000409 ({exit_code})"),
            primary_button_label: Some("关闭光影并重启".to_string()),
            primary_fix: Some(FixAction::SoftResetRenderPacks {
                disable_shaderpack: true,
                clear_resourcepacks: false,
                auto_relaunch: true,
            }),
            alternative_fixes: Vec::new(),
        }),
        -805306369 => {
            let mem = probe_system_memory(JavaArch::X86_64);
            let prev = current_xmx_mb
                .or_else(|| instance.jvm_max_mb.map(|v| v as u32))
                .unwrap_or(mem.recommended_max_mb);
            let next = (prev + 2048)
                .min(((mem.total_ram_mb as f64) * 0.7) as u32)
                .max(prev);
            Some(DiagnosedIssue {
                rule_id: "D1_JAVA_HEAP_SPACE_OOM".to_string(),
                domain: CrashDomain::MemoryAndPageFile,
                confidence: 82,
                title_zh: "游戏窗口无响应被关闭".to_string(),
                explanation_zh: "可能是内存不足或加载大型整合包耗时较长，建议适当调高内存。"
                    .to_string(),
                evidence_snippet: format!("Windows HungApp termination code {exit_code}"),
                primary_button_label: (next > prev)
                    .then(|| format!("调高内存至 {next} MiB 并重启")),
                primary_fix: (next > prev).then_some(FixAction::IncreaseJvmHeapMemory {
                    previous_mb: prev,
                    recommended_mb: next,
                    auto_relaunch: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        -1073741515 | -1073741701 => Some(DiagnosedIssue {
            rule_id: "G3_UNSATISFIED_LINK_NATIVES_ERROR".to_string(),
            domain: CrashDomain::CoreFilesAndLocks,
            confidence: 90,
            title_zh: format!(
                "缺少系统运行库或支持库不匹配（{}）",
                format_exit_code_hex(exit_code)
            ),
            explanation_zh: "可能缺少 VC++ 运行库或支持库损坏，可尝试重新提取支持库。".to_string(),
            evidence_snippet: format!(
                "Exit code: {} ({exit_code})",
                format_exit_code_hex(exit_code)
            ),
            primary_button_label: Some("重新提取支持库并重启".to_string()),
            primary_fix: Some(FixAction::SystemEnvironmentRepair {
                verify_and_repair_libraries: true,
                re_extract_ascii_natives: true,
                kill_zombie_pids: Vec::new(),
                silent_refresh_account_id: None,
                open_system_clock_sync: false,
                open_external_guide_url: None,
                auto_relaunch: true,
            }),
            alternative_fixes: Vec::new(),
        }),
        -1073741819 if hs_err.dll_kind.is_none() => Some(DiagnosedIssue {
            rule_id: "E2_AMD_OPENGL_DRIVER_CRASH".to_string(),
            domain: CrashDomain::GpuAndDriver,
            confidence: 80,
            title_zh: "游戏发生内存访问错误（0xC0000005）".to_string(),
            explanation_zh:
                "通常与显卡驱动、光影或帧率监控软件有关，建议先关闭光影并更新显卡驱动。".to_string(),
            evidence_snippet: "NTSTATUS 0xC0000005 (STATUS_ACCESS_VIOLATION)".to_string(),
            primary_button_label: Some("关闭光影并重启".to_string()),
            primary_fix: Some(FixAction::SoftResetRenderPacks {
                disable_shaderpack: true,
                clear_resourcepacks: false,
                auto_relaunch: true,
            }),
            alternative_fixes: Vec::new(),
        }),
        137 => Some(DiagnosedIssue {
            rule_id: "D2_WINDOWS_PAGEFILE_NATIVE_COMMIT_OOM".to_string(),
            domain: CrashDomain::MemoryAndPageFile,
            confidence: 88,
            title_zh: "系统内存耗尽导致游戏被关闭（退出代码 137）".to_string(),
            explanation_zh: "系统可用内存不足，建议调低游戏分配的内存后重启。".to_string(),
            evidence_snippet: "Process killed by SIGKILL (exit code 137)".to_string(),
            primary_button_label: Some("降低分配内存".to_string()),
            primary_fix: Some(FixAction::ResolveNativePageFileExhaustion {
                safe_lower_xmx_mb: Some(3072),
                open_windows_pagefile_dialog: false,
            }),
            alternative_fixes: Vec::new(),
        }),
        _ => None,
    }
}
