use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::SystemTime;

use core_auth::{AccountClaimRegistry, CredentialVault};
use core_db::{AccountRow, Database, InstanceRow, RunningProcessRow};
use core_installer::ensure_vanilla_files_ready;
use core_java::{ensure_windows_high_performance_gpu, probe_system_memory};
use core_net::NetClient;
use core_types::{
    AppError, AppResult, InstanceLockManager, ResolvedAppPaths, SafeJsUint, TaskKind, TaskRegistry,
    unix_timestamp_ms,
};
use parking_lot::Mutex;
use tokio::process::Command;
use tokio::sync::Notify;
use uuid::Uuid;

use super::guardian::{GuardianSpawnContext, spawn_process_guardian};
use super::reconcile::query_os_process_start_time;
use super::spawn_helpers::{
    NativesDirCleanupGuard, extract_natives_and_strip_signatures,
    maybe_upgrade_java_for_mod_bytecode, prepare_account_credentials_for_launch,
    spawn_pipe_pump_task, version_uses_access_token,
};
use super::{ActiveProcessEntry, GameProcessManager, RunningInstanceInfo, resolve_game_dir};
use crate::argfile::SecretArgFileGuard;
use crate::args::{LaunchArgContext, LaunchTargetOverride, build_launch_command};
use crate::crash_analyzer::collector::DualZoneProcessBuffer;
use crate::hooks::{
    HookEnvContext, build_clean_launch_env, prepare_hook_argv, run_lifecycle_hook_checked,
};
use crate::ime_guard::{
    ImeSessionGuard, detect_instance_ingame_ime_mod, watch_and_bind_game_window,
};
use crate::log_stream::{LogLevel, LogStreamKind};
use crate::options_lang::ensure_default_chinese_options;

impl GameProcessManager {
    #[allow(clippy::too_many_arguments)]
    pub async fn launch_vanilla_instance(
        &self,
        db: &Database,
        net: &NetClient,
        paths: &ResolvedAppPaths,
        tasks: &TaskRegistry,
        locks: &InstanceLockManager,
        vault: &CredentialVault,
        claims: &AccountClaimRegistry,
        ms_client_id: Option<&str>,
        instance: &InstanceRow,
        account: &AccountRow,
    ) -> AppResult<RunningInstanceInfo> {
        self.launch_instance_with_target(
            db,
            net,
            paths,
            tasks,
            locks,
            vault,
            claims,
            ms_client_id,
            instance,
            account,
            None,
        )
        .await
    }

    /// Full end-to-end launch pipeline holding `instance_locks` across preparation, pending
    /// mutation drain, 4-stage hooks (`Pre-Load` / `Pre-Launch` / `Wrapper` / `Post-Exit`),
    /// zero-hook IME guard, natives extraction, process spawn, and automatic crash forensics.
    #[allow(clippy::too_many_arguments)]
    pub async fn launch_instance_with_target(
        &self,
        db: &Database,
        net: &NetClient,
        paths: &ResolvedAppPaths,
        tasks: &TaskRegistry,
        locks: &InstanceLockManager,
        vault: &CredentialVault,
        claims: &AccountClaimRegistry,
        ms_client_id: Option<&str>,
        instance: &InstanceRow,
        account: &AccountRow,
        target_override: Option<LaunchTargetOverride>,
    ) -> AppResult<RunningInstanceInfo> {
        let owner_token = Uuid::now_v7();
        let inst_id = instance.id.clone();

        Box::pin(locks.scope_owner(owner_token, async {
            let _lock_guard = locks.try_acquire(&inst_id, "准备启动游戏与补全文件")?;
            if self.is_running(&inst_id) {
                return Err(AppError::InstanceBusy {
                    instance_id: inst_id.clone(),
                    reason: "该实例游戏已在运行中".to_string(),
                });
            }

            let mut instance = db.get_instance(&inst_id).await?.ok_or_else(|| {
                AppError::Validation(format!("游戏实例不存在或已被删除: {inst_id}"))
            })?;

            self.log_ring.insert(
                instance.id.clone(),
                Mutex::new(VecDeque::with_capacity(256)),
            );
            let seq_counter = Arc::new(AtomicU64::new(0));
            self.log_seq
                .insert(instance.id.clone(), seq_counter.clone());
            self.latest_crashes.remove(&instance.id);
            self.last_launch_context.insert(
                instance.id.clone(),
                (account.id.clone(), target_override.clone()),
            );

            let task_node = tasks.create_task(
                format!("准备启动：{} ({})", instance.name, instance.mc_version),
                TaskKind::DownloadAssets,
                1,
                0,
            );

            let mgr_for_hook_logs = self.clone();
            let inst_id_for_hook = instance.id.clone();
            let hook_log_cb = move |lvl: LogLevel, msg: String| {
                mgr_for_hook_logs.emit_system_line(&inst_id_for_hook, lvl, msg);
            };

            let prep_spawn = async {
                let instance_root = paths.instances_dir.join(&instance.id);
                let game_dir = resolve_game_dir(paths, &instance);
                fs::create_dir_all(&game_dir).map_err(|e| AppError::io("创建游戏运行目录", e))?;
                let _ = fs::create_dir_all(game_dir.join("server-resource-packs"));
                ensure_default_chinese_options(&game_dir, &instance.mc_version);

                if let Some(hook) = instance
                    .pre_load_hook
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    task_node.checkpoint().await?;
                    task_node.set_message("正在执行元数据加载前钩子 (pre_load_hook)...");
                    let hctx = HookEnvContext {
                        instance_id: &instance.id,
                        instance_name: &instance.name,
                        instance_root: &instance_root,
                        game_dir: &game_dir,
                        java_executable: instance.java_override_path.as_deref(),
                        java_args_joined: instance.extra_jvm_args.as_deref(),
                        exit_code: None,
                        exit_reason: None,
                    };
                    run_lifecycle_hook_checked(
                        "Pre-Load",
                        hook,
                        &hctx,
                        Some(&task_node),
                        Some(120),
                        hook_log_cb.clone(),
                    )
                    .await?;
                    if let Some(reloaded) = db.get_instance(&inst_id).await? {
                        instance = reloaded;
                    }
                }

                let _ = core_storage::apply_pending_mutations(db, paths, &instance.id, &game_dir)
                    .await;

                if instance.last_exit_abnormal {
                    self.emit_system_line(
                        &instance.id,
                        LogLevel::Warn,
                        "检测到上次游戏非正常退出，本次启动已自动触发核心依赖库完整性自检"
                            .to_string(),
                    );
                }

                let mut prepared = Box::pin(ensure_vanilla_files_ready(
                    net,
                    db,
                    paths,
                    &instance,
                    &game_dir,
                    Some(&task_node),
                ))
                .await?;

                if instance.last_exit_abnormal {
                    let _ = db.clear_instance_abnormal_flag(&instance.id).await;
                }

                maybe_upgrade_java_for_mod_bytecode(
                    self,
                    net,
                    db,
                    paths,
                    &instance,
                    &game_dir,
                    &task_node,
                    &mut prepared,
                )
                .await?;

                task_node.checkpoint().await?;
                task_node.set_message("正在验证账号凭据...");
                let (auth_token, authlib_jvm_args, user_type, claim_guard) =
                    prepare_account_credentials_for_launch(
                        net,
                        db,
                        paths,
                        vault,
                        claims,
                        ms_client_id,
                        account,
                    )
                    .await?;

                task_node.checkpoint().await?;
                if let Some(hook) = instance
                    .pre_launch_hook
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    task_node.set_message("正在执行启动前钩子命令 (pre_launch_hook)...");
                    let hctx = HookEnvContext {
                        instance_id: &instance.id,
                        instance_name: &instance.name,
                        instance_root: &instance_root,
                        game_dir: &game_dir,
                        java_executable: Some(&prepared.java_runtime.javaw_path),
                        java_args_joined: instance.extra_jvm_args.as_deref(),
                        exit_code: None,
                        exit_reason: None,
                    };
                    run_lifecycle_hook_checked(
                        "Pre-Launch",
                        hook,
                        &hctx,
                        Some(&task_node),
                        Some(120),
                        hook_log_cb.clone(),
                    )
                    .await?;
                }

                let launch_id = Uuid::now_v7().simple().to_string();
                let java_exe_to_spawn = PathBuf::from(&prepared.java_runtime.javaw_path);
                if instance.gpu_preference == "high_performance" {
                    let _ = ensure_windows_high_performance_gpu(&java_exe_to_spawn);
                }

                let (natives_dir, effective_classpath) = extract_natives_and_strip_signatures(
                    instance_root.clone(),
                    launch_id,
                    prepared.native_jars.clone(),
                    prepared.strip_client_jar_signatures,
                    prepared.client_jar.clone(),
                    prepared.client_jar_filename.clone(),
                    prepared.classpath_jars.clone(),
                )
                .await?;
                let mut natives_guard = NativesDirCleanupGuard(Some(natives_dir.clone()));

                let mem_info = probe_system_memory(prepared.java_runtime.arch);
                let max_mb = if instance.jvm_memory_mode == "manual" {
                    instance
                        .jvm_max_mb
                        .map(|m| m.clamp(256, 65536) as u32)
                        .unwrap_or(mem_info.recommended_max_mb)
                } else {
                    mem_info.recommended_max_mb
                };

                let argfile_guard = if prepared.java_runtime.major_version >= 9
                    && auth_token.len() > 4
                    && version_uses_access_token(&prepared.version_json)
                {
                    SecretArgFileGuard::create_for_token(&instance_root, &auth_token)?
                } else {
                    None
                };
                let argfile_cli_opt = argfile_guard.as_ref().map(|g| {
                    g.cli_arg_for_launch(
                        &instance_root,
                        &game_dir,
                        prepared.java_runtime.major_version,
                    )
                });

                let built = build_launch_command(&LaunchArgContext {
                    version_json: &prepared.version_json,
                    java: &prepared.java_runtime,
                    game_dir: &game_dir,
                    natives_dir: &natives_dir,
                    assets_root: &prepared.assets_root,
                    virtual_assets_dir: prepared
                        .virtual_assets_dir
                        .as_deref()
                        .or(prepared.map_to_resources_dir.as_deref()),
                    libraries_dir: &paths.store_dir.join("libraries"),
                    client_jar_filename: &prepared.client_jar_filename,
                    classpath_jars: &effective_classpath,
                    player_name: &account.username,
                    player_uuid: &account.uuid,
                    access_token: &auth_token,
                    user_type,
                    max_memory_mb: max_mb,
                    total_ram_mb: mem_info.total_ram_mb,
                    gc_preset: &instance.jvm_gc_preset,
                    extra_jvm_args: instance.extra_jvm_args.as_deref(),
                    extra_component_jvm_args: &prepared.extra_jvm_args,
                    authlib_jvm_args: &authlib_jvm_args,
                    token_argfile_cli: argfile_cli_opt.as_deref(),
                    target_override: target_override.as_ref(),
                });

                let jvm_args_joined = built.jvm_args.join(" ");
                let launch_env_ctx = HookEnvContext {
                    instance_id: &instance.id,
                    instance_name: &instance.name,
                    instance_root: &instance_root,
                    game_dir: &game_dir,
                    java_executable: Some(&prepared.java_runtime.javaw_path),
                    java_args_joined: Some(&jvm_args_joined),
                    exit_code: None,
                    exit_reason: None,
                };
                let (clean_env, hook_vars) = build_clean_launch_env(&launch_env_ctx);

                let wrapper_tokens: Vec<String> = match instance
                    .wrapper_command
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(raw_wrap) => prepare_hook_argv(raw_wrap, &hook_vars)?,
                    None => Vec::new(),
                };
                let uses_wrapper = !wrapper_tokens.is_empty();

                let should_use_win32_ime = match instance.ime_guard_policy.as_str() {
                    "off" => false,
                    "force_en" | "force_en_us" => true,
                    _ => detect_instance_ingame_ime_mod(db, &instance.id)
                        .await
                        .is_none(),
                };
                let ime_guard = if should_use_win32_ime {
                    ImeSessionGuard::acquire_for_game_session().map(Arc::new)
                } else {
                    None
                };

                let mut cmd =
                    if let Some((wrapper_prog, wrapper_args)) = wrapper_tokens.split_first() {
                        let mut c = Command::new(wrapper_prog);
                        c.args(wrapper_args).arg(&java_exe_to_spawn);
                        c
                    } else {
                        Command::new(&java_exe_to_spawn)
                    };

                cmd.current_dir(&game_dir)
                    .env_clear()
                    .envs(&clean_env)
                    .args(&built.jvm_args)
                    .arg(&built.main_class)
                    .args(&built.game_args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());

                #[cfg(target_os = "windows")]
                {
                    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                    cmd.creation_flags(CREATE_NO_WINDOW);
                }

                let process_start_wallclock = SystemTime::now();
                let child = cmd.spawn().map_err(|e| {
                    AppError::io(format!("启动 Java 进程 {}", java_exe_to_spawn.display()), e)
                })?;

                natives_guard.0 = None;
                Ok::<_, AppError>((
                    instance_root,
                    game_dir,
                    prepared,
                    auth_token,
                    claim_guard,
                    natives_dir,
                    max_mb,
                    argfile_guard,
                    built,
                    uses_wrapper,
                    ime_guard,
                    process_start_wallclock,
                    child,
                ))
            }
            .await;

            let (
                instance_root,
                game_dir,
                prepared,
                auth_token,
                claim_guard,
                natives_dir,
                max_mb,
                argfile_guard,
                built,
                uses_wrapper,
                ime_guard,
                process_start_wallclock,
                mut child,
            ) = match prep_spawn {
                Ok(v) => v,
                Err(AppError::Canceled) => {
                    task_node.mark_canceled("已取消启动准备");
                    return Err(AppError::Canceled);
                }
                Err(err) => {
                    task_node.mark_failed(err.to_string());
                    return Err(err);
                }
            };

            task_node.mark_completed("游戏环境与账号已就绪，已拉起进程");

            let pid = child.id().unwrap_or(0);
            let started_at_ms = unix_timestamp_ms();
            let started_at_sec = (started_at_ms / 1000) as i64;
            let os_start_time_sec = query_os_process_start_time(pid)
                .await
                .unwrap_or(started_at_sec);

            let ime_watch_handle = if let Some(guard_arc) = ime_guard.clone()
                && pid > 0
            {
                Some(tokio::spawn(async move {
                    watch_and_bind_game_window(pid, &guard_arc).await;
                }))
            } else {
                None
            };

            self.emit_system_line(
                &instance.id,
                LogLevel::Info,
                format!(
                    "MorphCraft 已拉起 Minecraft {} [{}] (PID: {pid}, Java {} {:?}, -Xmx{}m, Main: {}, Token 隔离: {}, IME 护盾: {})",
                    instance.mc_version,
                    instance.primary_loader,
                    prepared.java_runtime.java_version,
                    prepared.java_runtime.arch,
                    max_mb,
                    built.main_class,
                    if argfile_guard.is_some() { "@argfile" } else { "direct" },
                    if ime_guard.is_some() { "Win32-EN" } else { "Mod/Off" }
                ),
            );

            let running_row = RunningProcessRow {
                pid: i64::from(pid),
                os_start_time_sec,
                instance_id: instance.id.clone(),
                started_at: started_at_sec,
                last_accounted_at: started_at_sec,
                latest_log_path: Some(
                    game_dir
                        .join("logs")
                        .join("latest.log")
                        .display()
                        .to_string(),
                ),
                post_exit_hook: instance.post_exit_hook.clone(),
            };
            let _ = db.record_running_process(&running_row).await;

            let manual_stop = Arc::new(AtomicBool::new(false));
            let exit_done = Arc::new(Notify::new());
            self.running.insert(
                instance.id.clone(),
                ActiveProcessEntry {
                    pid,
                    os_start_time_sec,
                    started_at_ms,
                    reattached: false,
                    paths: paths.clone(),
                    game_dir: Some(game_dir.clone()),
                    manual_stop: manual_stop.clone(),
                    exit_done: exit_done.clone(),
                },
            );

            let secret_vec = if auth_token.len() >= 8 {
                vec![auth_token]
            } else {
                Vec::new()
            };
            self.active_secrets
                .insert(instance.id.clone(), secret_vec.clone());
            let secrets = Arc::new(secret_vec);
            let forensic_buf = Arc::new(Mutex::new(DualZoneProcessBuffer::new()));

            let stdout_handle = child.stdout.take().map(|out_pipe| {
                spawn_pipe_pump_task(
                    out_pipe,
                    self.clone(),
                    instance.id.clone(),
                    LogStreamKind::Stdout,
                    secrets.clone(),
                    argfile_guard.clone(),
                    uses_wrapper,
                    seq_counter.clone(),
                    forensic_buf.clone(),
                )
            });
            let stderr_handle = child.stderr.take().map(|err_pipe| {
                spawn_pipe_pump_task(
                    err_pipe,
                    self.clone(),
                    instance.id.clone(),
                    LogStreamKind::Stderr,
                    secrets,
                    argfile_guard.clone(),
                    uses_wrapper,
                    seq_counter,
                    forensic_buf.clone(),
                )
            });

            spawn_process_guardian(GuardianSpawnContext {
                db: db.clone(),
                mgr: self.clone(),
                locks: locks.clone(),
                instance: instance.clone(),
                instance_root,
                natives_dir,
                paths: paths.clone(),
                game_dir,
                javaw_used: prepared.java_runtime.javaw_path.clone(),
                max_mb,
                pid,
                os_start_time_sec,
                started_at_sec,
                process_start_wallclock,
                claim_guard,
                argfile_guard,
                ime_guard,
                ime_watch_handle,
                manual_stop,
                exit_done,
                forensic_buf,
                stdout_handle,
                stderr_handle,
                child,
            });

            Ok(RunningInstanceInfo {
                instance_id: instance.id,
                pid,
                started_at_ms: SafeJsUint::new_saturating(started_at_ms),
                reattached_from_prior_session: false,
            })
        }))
        .await
    }
}
