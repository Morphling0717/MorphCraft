use super::IssueBuildContext;
use crate::crash_analyzer::fs_probes::{
    extract_context_block, find_world_with_valid_level_dat_old,
};
use crate::crash_analyzer::types::{CrashDomain, DiagnosedIssue, FixAction};

pub(super) fn try_build_gpu_world_or_auth_issue(
    rule_id: &str,
    domain: CrashDomain,
    confidence: u8,
    snippet: String,
    caps: Option<&regex::Captures<'_>>,
    ctx: &IssueBuildContext<'_>,
) -> Option<DiagnosedIssue> {
    match rule_id {
        "E6_EXTERNAL_OVERLAY_HOOK_CONFLICT" => {
            let hook = caps
                .and_then(|c| c.name("hook_dll"))
                .map(|m| m.as_str())
                .unwrap_or("RTSS / 帧率叠加层");
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: format!("帧率监控或屏幕叠加软件冲突（{hook}）"),
                explanation_zh:
                    "微星小飞机（RTSS）、Discord 覆盖层等软件与游戏图形渲染冲突，请暂时关闭或排除 javaw.exe 后重试。"
                        .to_string(),
                evidence_snippet: snippet,
                primary_button_label: None,
                primary_fix: None,
                alternative_fixes: Vec::new(),
            })
        }
        "E1_IGPU_MISBOUND_ON_DUAL_GPU_LAPTOP" => {
            let dll = caps
                .and_then(|c| c.name("igpu_dll"))
                .map(|m| m.as_str())
                .unwrap_or("Intel 核显驱动");
            let jpath = ctx.javaw_path_used.unwrap_or("").to_string();
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: format!("核显驱动崩溃（{dll}）"),
                explanation_zh: "游戏当前运行在集成显卡上，建议切换为独立显卡运行。".to_string(),
                evidence_snippet: snippet,
                primary_button_label: Some("切换为独立显卡并重启".to_string()),
                primary_fix: Some(FixAction::BindHighPerformanceGpu {
                    javaw_abs_path: jpath,
                    also_soft_disable_shader: true,
                    auto_relaunch: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        "E2_AMD_OPENGL_DRIVER_CRASH" | "E3_NVIDIA_DRIVER_0XC0000409_OR_NVOGLV64" => {
            let is_amd = rule_id == "E2_AMD_OPENGL_DRIVER_CRASH";
            let dll = ctx
                .hs_err
                .problematic_dll
                .as_deref()
                .unwrap_or(if is_amd { "atio6axx.dll" } else { "nvoglv64.dll" });
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: format!(
                    "{} 显卡驱动崩溃（{dll}）",
                    if is_amd { "AMD" } else { "NVIDIA" }
                ),
                explanation_zh: format!(
                    "显卡驱动 `{dll}` 异常崩溃。可先尝试关闭光影，如仍崩溃请更新或回退显卡驱动。"
                ),
                evidence_snippet: snippet,
                primary_button_label: Some("关闭光影并重启".to_string()),
                primary_fix: Some(FixAction::SoftResetRenderPacks {
                    disable_shaderpack: true,
                    clear_resourcepacks: false,
                    auto_relaunch: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        "E4_GLFW_65542_OPENGL_NOT_SUPPORTED" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "当前显卡不支持 OpenGL（GLFW 65542）".to_string(),
            explanation_zh:
                "请检查是否安装或更新了显卡驱动；如果使用 Windows 远程桌面启动，请改用本机运行。"
                    .to_string(),
            evidence_snippet: snippet,
            primary_button_label: None,
            primary_fix: None,
            alternative_fixes: Vec::new(),
        }),
        "E5_SHADERPACK_GL_OPERATION_CRASH" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "光影加载失败".to_string(),
            explanation_zh:
                "当前光影与显卡驱动或 Mod 冲突，关闭光影后即可启动（不会删除光影文件）。"
                    .to_string(),
            evidence_snippet: snippet,
            primary_button_label: Some("关闭光影并重启".to_string()),
            primary_fix: Some(FixAction::SoftResetRenderPacks {
                disable_shaderpack: true,
                clear_resourcepacks: false,
                auto_relaunch: true,
            }),
            alternative_fixes: Vec::new(),
        }),
        "F1_NIGHTCONFIG_CORRUPTED_TOML"
        | "F2_JSON_CONFIG_PARSE_CORRUPTION"
        | "F3_OPTIONS_TXT_DOWNGRADE_CRASH"
        | "G5_FILE_ALREADY_EXISTS_CONFLICT" => {
            let mut targets: Vec<String> = ctx
                .forge
                .corrupted_configs
                .iter()
                .map(|h| h.file_name.clone())
                .collect();
            if rule_id == "F3_OPTIONS_TXT_DOWNGRADE_CRASH" {
                targets.push("options.txt".to_string());
            } else if let Some(c) = caps {
                for key in ["file", "jfile", "exists_file"] {
                    if let Some(m) = c.name(key) {
                        targets.push(m.as_str().trim().to_string());
                    }
                }
            }
            let has_server_cfg = ctx
                .forge
                .corrupted_configs
                .iter()
                .any(|h| h.config_type == "SERVER");
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: if has_server_cfg {
                    "存档配置文件（serverconfig）已损坏".to_string()
                } else if rule_id == "F3_OPTIONS_TXT_DOWNGRADE_CRASH" {
                    "游戏设置文件 options.txt 不兼容或损坏".to_string()
                } else {
                    "配置文件已损坏".to_string()
                },
                explanation_zh:
                    "部分配置文件可能因异常关机损坏，备份并重置受损文件后游戏将自动重新生成。"
                        .to_string(),
                evidence_snippet: if !ctx.forge.evidence_lines.is_empty() {
                    ctx.forge.evidence_lines.join("\n")
                } else {
                    snippet
                },
                primary_button_label: Some("重置损坏配置并重启".to_string()),
                primary_fix: Some(FixAction::ResetCorruptedConfigFiles {
                    relative_paths: targets,
                    scan_null_byte_tomls: true,
                    backup_old: true,
                    auto_relaunch: true,
                }),
                alternative_fixes: Vec::new(),
            })
        }
        "F4_CORRUPTED_WORLD_LEVEL_DAT" => {
            let world_name = find_world_with_valid_level_dat_old(ctx.game_dir);
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: "存档文件 level.dat 已损坏".to_string(),
                explanation_zh:
                    "存档数据可能因异常关机损坏，可尝试使用同目录下的备份文件 level.dat_old 恢复。"
                        .to_string(),
                evidence_snippet: snippet,
                primary_button_label: world_name.as_ref().map(|w| format!("恢复存档「{w}」")),
                primary_fix: world_name
                    .map(|w| FixAction::RestoreWorldLevelDatFromOld { world_folder_name: w }),
                alternative_fixes: Vec::new(),
            })
        }
        "F5_TICKING_ENTITY_OR_BLOCK_CRASH" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "存档中存在出错的实体或方块".to_string(),
            explanation_zh:
                "游戏在加载某个实体或方块时崩溃，请查看日志中的坐标和相关 Mod，或恢复之前的备份。"
                    .to_string(),
            evidence_snippet: extract_context_block(ctx.corpus, "-- ", 8).unwrap_or(snippet),
            primary_button_label: None,
            primary_fix: None,
            alternative_fixes: Vec::new(),
        }),
        "G1_CORRUPTED_LIBRARIES_OR_INCOMPLETE_LOADER" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "游戏文件不完整或已损坏".to_string(),
            explanation_zh: "部分核心文件或加载器文件缺失或损坏，重新校验补全即可修复。"
                .to_string(),
            evidence_snippet: snippet,
            primary_button_label: Some("补全游戏文件并重启".to_string()),
            primary_fix: Some(FixAction::SystemEnvironmentRepair {
                verify_and_repair_libraries: true,
                re_extract_ascii_natives: false,
                kill_zombie_pids: Vec::new(),
                silent_refresh_account_id: None,
                open_system_clock_sync: false,
                open_external_guide_url: None,
                auto_relaunch: true,
            }),
            alternative_fixes: Vec::new(),
        }),
        "G2_EXCLAMATION_OR_EQUALS_IN_PATH_BUG" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "游戏路径包含特殊符号 `!` 或 `=`".to_string(),
            explanation_zh:
                "游戏目录路径不能包含 `!` 或 `=`，请移动启动器到不含这些字符的文件夹。".to_string(),
            evidence_snippet: snippet,
            primary_button_label: None,
            primary_fix: None,
            alternative_fixes: Vec::new(),
        }),
        "G3_UNSATISFIED_LINK_NATIVES_ERROR" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "游戏支持库（Natives / LWJGL）加载失败".to_string(),
            explanation_zh:
                "可能是路径含特殊字符、文件残缺或缺少 VC++ 运行库，可尝试重新提取支持库。"
                    .to_string(),
            evidence_snippet: snippet,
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
        "G4_ZOMBIE_JAVAW_OR_DEFENDER_FILE_LOCK" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "游戏文件被其他程序占用".to_string(),
            explanation_zh: "存档或游戏文件可能被未完全退出的 Java 进程或杀毒软件占用。"
                .to_string(),
            evidence_snippet: snippet,
            primary_button_label: Some("清理残留 Java 进程并重启".to_string()),
            primary_fix: Some(FixAction::SystemEnvironmentRepair {
                verify_and_repair_libraries: false,
                re_extract_ascii_natives: false,
                kill_zombie_pids: Vec::new(),
                silent_refresh_account_id: None,
                open_system_clock_sync: false,
                open_external_guide_url: None,
                auto_relaunch: true,
            }),
            alternative_fixes: Vec::new(),
        }),
        "H1_EXPIRED_SESSION_TOKEN_401" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "账号登录状态已过期".to_string(),
            explanation_zh: "登录凭证已失效，刷新账号后重启即可。".to_string(),
            evidence_snippet: snippet,
            primary_button_label: Some("刷新账号并重启".to_string()),
            primary_fix: Some(FixAction::SystemEnvironmentRepair {
                verify_and_repair_libraries: false,
                re_extract_ascii_natives: false,
                kill_zombie_pids: Vec::new(),
                silent_refresh_account_id: Some(
                    ctx.instance
                        .bound_account_id
                        .clone()
                        .unwrap_or_else(|| "__active__".to_string()),
                ),
                open_system_clock_sync: false,
                open_external_guide_url: None,
                auto_relaunch: true,
            }),
            alternative_fixes: Vec::new(),
        }),
        "H2_PROFILE_PUBLIC_KEY_CLOCK_SKEW" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "系统时间不准确".to_string(),
            explanation_zh: "请在系统设置中同步日期和时间后再尝试联机。".to_string(),
            evidence_snippet: snippet,
            primary_button_label: Some("打开日期和时间设置".to_string()),
            primary_fix: Some(FixAction::SystemEnvironmentRepair {
                verify_and_repair_libraries: false,
                re_extract_ascii_natives: false,
                kill_zombie_pids: Vec::new(),
                silent_refresh_account_id: None,
                open_system_clock_sync: true,
                open_external_guide_url: None,
                auto_relaunch: false,
            }),
            alternative_fixes: Vec::new(),
        }),
        "H3_MSA_MULTIPLAYER_DISABLED_OR_1_16_5_OFFLINE" => Some(DiagnosedIssue {
            rule_id: rule_id.to_string(),
            domain,
            confidence,
            title_zh: "微软账号联机权限受限或 1.16.5 离线多人按钮被锁定".to_string(),
            explanation_zh:
                "若为微软正版账号，请前往 Xbox 隐私与在线安全页允许“加入多人游戏”并确保账号年龄满 18 岁；若为 1.16.4/1.16.5 离线账号，可安装离线多人修正模组或切换外置/正版账号。"
                    .to_string(),
            evidence_snippet: snippet,
            primary_button_label: Some("前往 Xbox 在线隐私设置页".to_string()),
            primary_fix: Some(FixAction::SystemEnvironmentRepair {
                verify_and_repair_libraries: false,
                re_extract_ascii_natives: false,
                kill_zombie_pids: Vec::new(),
                silent_refresh_account_id: None,
                open_system_clock_sync: false,
                open_external_guide_url: Some("https://account.xbox.com/Settings".to_string()),
                auto_relaunch: false,
            }),
            alternative_fixes: Vec::new(),
        }),
        "H4_YGGDRASIL_LITTLESKIN_OR_USERNAME_TRAP"
        | "H5_NETTY_DECODER_PACKET_TOO_BIG_OR_COLON" => {
            let is_user = rule_id == "H4_YGGDRASIL_LITTLESKIN_OR_USERNAME_TRAP";
            Some(DiagnosedIssue {
                rule_id: rule_id.to_string(),
                domain,
                confidence,
                title_zh: if is_user {
                    "角色名含非法字符或账号类型与服务器验证模式不匹配".to_string()
                } else {
                    "联机网络协议包异常或模组列表与服务端不一致".to_string()
                },
                explanation_zh: if is_user {
                    "离线角色名仅支持英文字母、数字与下划线；同时请确认正版验证服须使用微软正版账号登录。"
                        .to_string()
                } else {
                    "请检查客户端与服务端的 Mod 版本是否完全一致，若提示 Connection throttled 请等待 5 秒后重试。"
                        .to_string()
                },
                evidence_snippet: snippet,
                primary_button_label: None,
                primary_fix: None,
                alternative_fixes: Vec::new(),
            })
        }
        _ => None,
    }
}
