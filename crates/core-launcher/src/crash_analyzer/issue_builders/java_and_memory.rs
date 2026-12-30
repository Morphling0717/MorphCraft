use core_java::{JavaArch, probe_system_memory};

use super::IssueBuildContext;
use crate::crash_analyzer::types::{AlternativeFixOption, CrashDomain, DiagnosedIssue, FixAction};

pub(super) fn try_build_java_or_memory_issue(
    rule_id: &str,
    domain: CrashDomain,
    confidence: u8,
    snippet: &str,
    caps: Option<&regex::Captures<'_>>,
    ctx: &IssueBuildContext<'_>,
) -> Option<DiagnosedIssue> {
    match rule_id {
        "A1_JAVA_CLASS_TOO_NEW" => {
            let target_major = caps
                .and_then(|c| c.name("major"))
                .and_then(|m| m.as_str().parse::<u32>().ok())
                .map(|maj| maj.saturating_sub(44).max(8))
                .or_else(|| {
                    caps.and_then(|c| c.name("compat_ver"))
                        .and_then(|m| m.as_str().parse::<u32>().ok())
                })
                .unwrap_or(21);
            let cls = caps
                .and_then(|c| c.name("cls"))
                .map(|m| m.as_str())
                .unwrap_or("游戏/模组类");
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: format!("Java 版本过低，需要 Java {target_major}"),
                explanation_zh: format!(
                    "加载 `{cls}` 需要 Java {target_major} 及以上版本，请切换 Java 后重启。"
                ),
                evidence_snippet: snippet.to_string(),
                primary_button_label: Some(format!("切换为 Java {target_major} 并重启")),
                primary_fix: Some(FixAction::SwitchManagedJava {
                    target_major,
                    require_64bit: true,
                    prefer_full_javafx: false,
                    auto_relaunch: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        "A2_JAVA9_PLUS_ON_LEGACY_FORGE" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "Java 版本过高，此版本需要 Java 8".to_string(),
            explanation_zh: "Minecraft 1.12.2 及更早版本的 Forge 需要使用 Java 8 运行。"
                .to_string(),
            evidence_snippet: snippet.to_string(),
            primary_button_label: Some("切换为 Java 8 并重启".to_string()),
            primary_fix: Some(FixAction::SwitchManagedJava {
                target_major: 8,
                require_64bit: true,
                prefer_full_javafx: false,
                auto_relaunch: true,
            }),
            alternative_fixes: Vec::new(),
        }),
        "A3_MODLAUNCHER8_JDK8U321_CONFLICT" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "旧版 Forge 与当前 Java 8 不兼容".to_string(),
            explanation_zh:
                "1.16.5 旧版 Forge 与新版 Java 8 存在兼容冲突，将 Forge 更新至 36.2.39 及以上版本即可解决。"
                    .to_string(),
            evidence_snippet: snippet.to_string(),
            primary_button_label: Some("更新 Forge 并重启".to_string()),
            primary_fix: Some(FixAction::UpgradeLoaderVersion {
                loader_uid: "net.minecraftforge".to_string(),
                recommended_min_version: Some("36.2.39".to_string()),
                auto_relaunch: true,
            }),
            alternative_fixes: vec![AlternativeFixOption {
                label: "切换为 Java 11 并重启".to_string(),
                action: FixAction::SwitchManagedJava {
                    target_major: 11,
                    require_64bit: true,
                    prefer_full_javafx: false,
                    auto_relaunch: true,
                },
            }],
        }),
        "A4_MISSING_NASHORN_OR_JAVAFX" => {
            let need_javafx = caps.and_then(|c| c.name("javafx")).is_some();
            let target_major = if need_javafx { 17 } else { 11 };
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: if need_javafx {
                    "当前 Java 缺少 JavaFX 组件".to_string()
                } else {
                    "当前 Java 缺少 Nashorn 组件".to_string()
                },
                explanation_zh: if need_javafx {
                    "部分 Mod 需要带 JavaFX 的 Java 运行环境。".to_string()
                } else {
                    "Java 15 及以上已移除 Nashorn，老版本 Mod 建议改用 Java 8 或 Java 11。"
                        .to_string()
                },
                evidence_snippet: snippet.to_string(),
                primary_button_label: Some(format!("切换为 Java {target_major} 并重启")),
                primary_fix: Some(FixAction::SwitchManagedJava {
                    target_major,
                    require_64bit: true,
                    prefer_full_javafx: need_javafx,
                    auto_relaunch: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        "A5_JVM_32BIT_ADDRESS_LIMIT" => {
            let target_major = core_java::required_java_major(&ctx.instance.mc_version, None);
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: "当前使用了 32 位 Java，无法分配足够内存".to_string(),
                explanation_zh: "32 位 Java 最多只能分配约 1.5 GB 内存，请切换为 64 位 Java。"
                    .to_string(),
                evidence_snippet: snippet.to_string(),
                primary_button_label: Some(format!("切换为 64 位 Java {target_major} 并重启")),
                primary_fix: Some(FixAction::SwitchManagedJava {
                    target_major,
                    require_64bit: true,
                    prefer_full_javafx: false,
                    auto_relaunch: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        "A6_OPENJ9_OR_BAD_EXTRA_JVM_ARGS" => {
            if let Some(flag) = caps
                .and_then(|c| c.name("bad_flag"))
                .map(|m| m.as_str().to_string())
            {
                Some(DiagnosedIssue {
                    rule_id: rule_id.to_string(),
                    domain,
                    confidence,
                    title_zh: format!("JVM 参数不被当前 Java 支持：`{flag}`"),
                    explanation_zh: format!(
                        "自定义 JVM 参数中包含当前 Java 无法识别的参数 `{flag}`。"
                    ),
                    evidence_snippet: snippet.to_string(),
                    primary_button_label: Some("清除无效参数并重启".to_string()),
                    primary_fix: Some(FixAction::SanitizeInvalidJvmArgs {
                        offending_flags: vec![flag],
                        auto_relaunch: true,
                    }),
                    alternative_fixes: Vec::new(),
                })
            } else {
                let target_major = core_java::required_java_major(&ctx.instance.mc_version, None);
                Some(DiagnosedIssue {
                    rule_id: rule_id.to_string(),
                    domain,
                    confidence,
                    title_zh: "不支持 OpenJ9 虚拟机".to_string(),
                    explanation_zh: "部分加载器和 Mod 不兼容 OpenJ9，请改用标准 HotSpot Java。"
                        .to_string(),
                    evidence_snippet: snippet.to_string(),
                    primary_button_label: Some(format!("切换为 Java {target_major} 并重启")),
                    primary_fix: Some(FixAction::SwitchManagedJava {
                        target_major,
                        require_64bit: true,
                        prefer_full_javafx: false,
                        auto_relaunch: true,
                    }),
                    alternative_fixes: Vec::new(),
                })
            }
        }
        "D2_WINDOWS_PAGEFILE_NATIVE_COMMIT_OOM" => {
            let mem = probe_system_memory(JavaArch::X86_64);
            let cur = ctx
                .current_xmx_mb
                .or_else(|| ctx.instance.jvm_max_mb.map(|v| v as u32))
                .unwrap_or(mem.recommended_max_mb);
            let safe_cap = ((mem.total_ram_mb as f64) * 0.55) as u32;
            let safe_lower =
                (cur > safe_cap && safe_cap >= 2048).then_some(safe_cap.clamp(2048, 8192));
            let mem_detail = match (ctx.hs_err.phys_free_mb, ctx.hs_err.swap_free_mb) {
                (Some(p), Some(s)) => {
                    format!("（现场快照：物理内存剩余 {p} MiB，系统分页/交换区仅剩 {s} MiB）")
                }
                _ => String::new(),
            };
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: "系统内存或虚拟内存不足".to_string(),
                explanation_zh: format!(
                    "系统可用内存和虚拟内存不足{mem_detail}。请不要盲目调大游戏内存，建议开启 Windows 虚拟内存或适当调低分配内存。"
                ),
                evidence_snippet: snippet.to_string(),
                primary_button_label: Some(if let Some(low) = safe_lower {
                    format!("调整内存至 {low} MiB 并打开虚拟内存设置")
                } else {
                    "打开 Windows 虚拟内存设置".to_string()
                }),
                primary_fix: Some(FixAction::ResolveNativePageFileExhaustion {
                    safe_lower_xmx_mb: safe_lower,
                    open_windows_pagefile_dialog: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        "D1_JAVA_HEAP_SPACE_OOM" => {
            let mem = probe_system_memory(JavaArch::X86_64);
            let prev = ctx
                .current_xmx_mb
                .or_else(|| ctx.instance.jvm_max_mb.map(|v| v as u32))
                .unwrap_or(2048);
            let ceiling = ((mem.total_ram_mb as f64) * 0.72) as u32;
            let next = (prev.saturating_add(2048))
                .min(ceiling.max(4096))
                .max(prev + 1024);
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: format!("游戏内存不足（当前 {prev} MiB）"),
                explanation_zh: format!(
                    "当前分配的内存（{prev} MiB）不足，系统总内存 {} MiB，建议提高至 {next} MiB。",
                    mem.total_ram_mb
                ),
                evidence_snippet: snippet.to_string(),
                primary_button_label: Some(format!("调高内存至 {next} MiB 并重启")),
                primary_fix: Some(FixAction::IncreaseJvmHeapMemory {
                    previous_mb: prev,
                    recommended_mb: next,
                    auto_relaunch: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        "D3_DIRECT_BUFFER_OR_METASPACE_OOM" => {
            let kind = caps
                .and_then(|c| c.name("kind"))
                .map(|m| m.as_str())
                .unwrap_or("Direct buffer / Metaspace");
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: format!("JVM 内存限制过小（{kind}）"),
                explanation_zh: "自定义 JVM 参数中的内存上限过小，清除相关限制参数后即可恢复。"
                    .to_string(),
                evidence_snippet: snippet.to_string(),
                primary_button_label: Some("清除限制参数并重启".to_string()),
                primary_fix: Some(FixAction::SanitizeInvalidJvmArgs {
                    offending_flags: vec![
                        "-XX:MaxDirectMemorySize".to_string(),
                        "-XX:MaxMetaspaceSize".to_string(),
                        "-XX:CompressedClassSpaceSize".to_string(),
                    ],
                    auto_relaunch: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        "D4_RESOURCEPACK_ATLAS_OVERFLOW" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "高清资源包超出显卡支持上限".to_string(),
            explanation_zh:
                "当前启用的高清资源包超出了显卡支持的最大纹理尺寸，取消启用资源包即可正常进入游戏（不会删除文件）。"
                    .to_string(),
            evidence_snippet: snippet.to_string(),
            primary_button_label: Some("停用资源包并重启".to_string()),
            primary_fix: Some(FixAction::SoftResetRenderPacks {
                disable_shaderpack: false,
                clear_resourcepacks: true,
                auto_relaunch: true,
            }),
            alternative_fixes: Vec::new(),
        }),
        _ => None,
    }
}
