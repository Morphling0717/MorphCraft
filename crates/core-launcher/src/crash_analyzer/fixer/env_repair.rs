use std::path::Path;

use core_auth::{
    AccountClaimRegistry, CredentialVault, prepare_microsoft_launch_token_opts,
    prepare_yggdrasil_launch_token_opts,
};
use core_db::{Database, InstanceRow};
use core_installer::{ensure_vanilla_files_ready, invalidate_instance_install_lock};
use core_net::NetClient;
use core_types::{AppError, AppResult, ResolvedAppPaths, TaskKind, TaskRegistry};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

use crate::crash_analyzer::types::FixExecutionResultDto;
use crate::natives::{FORCE_ASCII_NATIVES_MARKER, cleanup_stale_natives_dirs};

#[allow(clippy::too_many_arguments)]
pub(super) async fn exec_system_environment_repair(
    db: &Database,
    net: &NetClient,
    paths: &ResolvedAppPaths,
    tasks: &TaskRegistry,
    vault: &CredentialVault,
    claims: &AccountClaimRegistry,
    ms_client_id: Option<&str>,
    inst: &InstanceRow,
    instance_root: &Path,
    game_dir: &Path,
    last_launch_account_id: Option<&str>,
    verify_and_repair_libraries: bool,
    re_extract_ascii_natives: bool,
    kill_zombie_pids: &[u32],
    silent_refresh_account_id: Option<&str>,
    open_system_clock_sync: bool,
    open_external_guide_url: Option<&str>,
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let mut details = Vec::new();
    if re_extract_ascii_natives {
        let root_owned = instance_root.to_path_buf();
        let _ = tokio::task::spawn_blocking(move || {
            let _ = std::fs::create_dir_all(&root_owned);
            let _ = std::fs::write(root_owned.join(FORCE_ASCII_NATIVES_MARKER), b"1");
            cleanup_stale_natives_dirs(&root_owned, None);
        })
        .await;
        details.push("已启用纯英文路径 Natives 解压保护并清理旧缓存".to_string());
    }
    if verify_and_repair_libraries {
        let task = tasks.create_task(
            format!("校验并修复版本文件：{}", inst.name),
            TaskKind::DownloadAssets,
            1,
            0,
        );
        // Invalidate `instances/<id>/.install-lock.json` so `ensure_vanilla_files_ready` runs full SHA-1 verification!
        invalidate_instance_install_lock(paths, &inst.id);
        match ensure_vanilla_files_ready(net, db, paths, inst, game_dir, Some(&task)).await {
            Ok(_) => {
                let _ = db.clear_instance_abnormal_flag(&inst.id).await;
                task.mark_completed("核心依赖库与加载器校验补全完成");
                details.push("已强校验并补齐全部游戏核心与加载器依赖库".to_string());
            }
            Err(AppError::Canceled) => {
                task.mark_canceled("已取消文件修复");
                return Err(AppError::Canceled);
            }
            Err(err) => {
                task.mark_failed(err.to_string());
                return Err(err);
            }
        }
    }

    let gdir_owned = game_dir.to_path_buf();
    let pids_owned = kill_zombie_pids.to_vec();
    let killed =
        tokio::task::spawn_blocking(move || kill_zombie_javaw_processes(&gdir_owned, &pids_owned))
            .await
            .unwrap_or(0);
    if killed > 0 {
        details.push(format!("已清理 {killed} 个占用目录锁的残留 Java 进程"));
    }

    if let Some(req_acc) = silent_refresh_account_id {
        let resolved_acc = if req_acc != "__active__" {
            db.get_account(req_acc).await.ok().flatten()
        } else {
            let preferred_id = inst.bound_account_id.as_deref().or(last_launch_account_id);
            match preferred_id {
                Some(aid) => db.get_account(aid).await.ok().flatten(),
                None => None,
            }
        };
        let target_acc = match resolved_acc {
            Some(acc) => Some(acc),
            None => db.get_default_account().await.ok().flatten(),
        };
        if let Some(acc) = target_acc {
            match acc.account_type.as_str() {
                "microsoft" => {
                    let _ = prepare_microsoft_launch_token_opts(
                        net,
                        db,
                        vault,
                        claims,
                        ms_client_id,
                        &acc,
                        true,
                    )
                    .await?;
                    details.push(format!("已强制刷新微软账号 {} 的登录令牌", acc.username));
                }
                "yggdrasil" => {
                    let _ = prepare_yggdrasil_launch_token_opts(net, db, vault, claims, &acc, true)
                        .await?;
                    details.push(format!("已强制刷新外置账号 {} 的登录令牌", acc.username));
                }
                _ => {}
            }
        }
    }
    if open_system_clock_sync {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", "", "ms-settings:dateandtime"])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
            details.push("已打开 Windows 日期与时间设置，请点击「立即同步」".to_string());
        }
    }
    if let Some(url) = open_external_guide_url {
        details.push(format!("参考官方排查地址: {url}"));
    }
    Ok(FixExecutionResultDto {
        applied_summary: "修复已完成".to_string(),
        created_snapshot_id: None,
        should_relaunch: auto_relaunch,
        details,
    })
}

fn normalized_path_segments(raw: &str) -> Vec<String> {
    let trimmed = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    let norm = trimmed.replace('\\', "/");
    let case_fold = cfg!(any(target_os = "windows", target_os = "macos"));
    norm.split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .map(|s| {
            if case_fold {
                s.to_ascii_lowercase()
            } else {
                s.to_string()
            }
        })
        .collect()
}

/// Checks whether a JVM CLI argument references `target_dir` (or a file inside it) strictly on
/// exact path-component boundaries so `instances/pack1` NEVER falsely matches `instances/pack10`.
pub fn arg_references_dir_on_component_boundary(raw_arg: &str, target_dir: &Path) -> bool {
    let target_str = dunce::simplified(target_dir).to_string_lossy();
    let target_segs = normalized_path_segments(&target_str);
    if target_segs.is_empty() {
        return false;
    }

    let check_candidate = |candidate: &str| -> bool {
        let cand_segs = normalized_path_segments(candidate);
        cand_segs.len() >= target_segs.len() && cand_segs[..target_segs.len()] == target_segs[..]
    };

    if check_candidate(raw_arg) {
        return true;
    }
    if let Some((_, rhs)) = raw_arg.split_once('=') {
        if check_candidate(rhs) {
            return true;
        }
        let sep = if cfg!(target_os = "windows") || rhs.contains(';') {
            ';'
        } else {
            ':'
        };
        for entry in rhs.split(sep) {
            if check_candidate(entry) {
                return true;
            }
        }
    }
    false
}

fn kill_zombie_javaw_processes(game_dir: &Path, explicit_pids: &[u32]) -> u32 {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_cmd(sysinfo::UpdateKind::OnlyIfNotSet),
    );
    let simplified_gdir = dunce::simplified(game_dir).to_path_buf();
    let mut killed = 0u32;
    for (pid, proc_ref) in sys.processes() {
        let pid_u32 = pid.as_u32();
        let name_lower = proc_ref.name().to_string_lossy().to_ascii_lowercase();
        if !name_lower.contains("java") {
            continue;
        }
        let matches_explicit = explicit_pids.contains(&pid_u32);
        let matches_game_dir = proc_ref.cmd().iter().any(|arg| {
            arg_references_dir_on_component_boundary(&arg.to_string_lossy(), &simplified_gdir)
        });
        if (matches_explicit || matches_game_dir) && proc_ref.kill() {
            killed += 1;
        }
    }
    killed
}
