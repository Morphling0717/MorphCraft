use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use core_auth::AccountClaimGuard;
use core_db::{Database, InstanceRow};
use core_types::{InstanceLockManager, ResolvedAppPaths, unix_timestamp_ms};
use parking_lot::Mutex;
use tokio::process::Child;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tracing::{info, warn};
use uuid::Uuid;

use super::GameProcessManager;
use crate::argfile::SecretArgFileGuard;
use crate::crash_analyzer::{
    CrashAnalyzerEngine,
    collector::{DualZoneProcessBuffer, collect_forensic_bundle},
};
use crate::hooks::{HookEnvContext, run_lifecycle_hook_checked};
use crate::ime_guard::ImeSessionGuard;
use crate::log_stream::LogLevel;

pub(super) struct GuardianSpawnContext {
    pub(super) db: Database,
    pub(super) mgr: GameProcessManager,
    pub(super) locks: InstanceLockManager,
    pub(super) instance: InstanceRow,
    pub(super) instance_root: PathBuf,
    pub(super) natives_dir: PathBuf,
    pub(super) paths: ResolvedAppPaths,
    pub(super) game_dir: PathBuf,
    pub(super) javaw_used: String,
    pub(super) max_mb: u32,
    pub(super) pid: u32,
    pub(super) os_start_time_sec: i64,
    pub(super) started_at_sec: i64,
    pub(super) process_start_wallclock: SystemTime,
    pub(super) claim_guard: AccountClaimGuard,
    pub(super) argfile_guard: Option<SecretArgFileGuard>,
    pub(super) ime_guard: Option<Arc<ImeSessionGuard>>,
    pub(super) ime_watch_handle: Option<JoinHandle<()>>,
    pub(super) manual_stop: Arc<AtomicBool>,
    pub(super) exit_done: Arc<Notify>,
    pub(super) forensic_buf: Arc<Mutex<DualZoneProcessBuffer>>,
    pub(super) stdout_handle: Option<JoinHandle<()>>,
    pub(super) stderr_handle: Option<JoinHandle<()>>,
    pub(super) child: Child,
}

/// Background lifecycle guardian: sole owner of exit accounting, log flush, post-exit hook,
/// zero-hook IME teardown, crash forensics broadcast, and deferred mutations.
pub(super) fn spawn_process_guardian(ctx: GuardianSpawnContext) {
    tokio::spawn(async move {
        let GuardianSpawnContext {
            db,
            mgr,
            locks,
            instance,
            instance_root,
            natives_dir,
            paths,
            game_dir,
            javaw_used,
            max_mb,
            pid,
            os_start_time_sec,
            started_at_sec,
            process_start_wallclock,
            claim_guard: _claim,
            argfile_guard,
            ime_guard: _ime_session,
            ime_watch_handle,
            manual_stop,
            exit_done,
            forensic_buf,
            stdout_handle,
            stderr_handle,
            mut child,
        } = ctx;

        let inst_id = instance.id.clone();
        let mut last_acc_sec = started_at_sec;
        let mut ticker = tokio::time::interval(Duration::from_secs(15));
        ticker.tick().await;

        let exit_code: i32 = loop {
            tokio::select! {
                status = child.wait() => {
                    match status {
                        Ok(st) => break st.code().unwrap_or(-1),
                        Err(err) => {
                            warn!(error = %err, "Waiting on game process failed");
                            break -1;
                        }
                    }
                }
                _ = ticker.tick() => {
                    let now_sec = (unix_timestamp_ms() / 1000) as i64;
                    let delta = (now_sec - last_acc_sec).max(0);
                    if delta > 0 {
                        let _ = db
                            .add_instance_playtime(&inst_id, delta, now_sec * 1000, None)
                            .await;
                        let _ = db
                            .update_running_process_accounted(i64::from(pid), os_start_time_sec, now_sec)
                            .await;
                        last_acc_sec = now_sec;
                    }
                }
            }
        };

        // Immediately stop the background HWND watcher once the game process exits!
        if let Some(h) = ime_watch_handle {
            h.abort();
        }

        if let Some(h) = stdout_handle {
            let _ = tokio::time::timeout(Duration::from_secs(2), h).await;
        }
        if let Some(h) = stderr_handle {
            let _ = tokio::time::timeout(Duration::from_secs(2), h).await;
        }

        let was_manual_stop = manual_stop.load(Ordering::SeqCst);
        let saw_fatal_marker = forensic_buf.lock().saw_launchwrapper_fatal_marker;
        let should_diagnose =
            (exit_code != 0 && !was_manual_stop) || (exit_code == 0 && saw_fatal_marker);
        let exit_reason = if was_manual_stop {
            "killed"
        } else if should_diagnose {
            "crashed"
        } else {
            "normal"
        };

        let now_sec = (unix_timestamp_ms() / 1000) as i64;
        let final_delta = (now_sec - last_acc_sec).max(0);
        let _ = db
            .add_instance_playtime(&inst_id, final_delta, now_sec * 1000, Some(should_diagnose))
            .await;
        let _ = db
            .delete_running_process(i64::from(pid), os_start_time_sec)
            .await;

        if let Some(af) = argfile_guard.as_ref() {
            af.wipe_now();
        }
        let is_reusable_natives_cache = natives_dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("natives-cache-"));
        if !is_reusable_natives_cache {
            let _ = fs::remove_dir_all(&natives_dir);
        }

        mgr.emit_system_line(
            &inst_id,
            if should_diagnose {
                LogLevel::Error
            } else {
                LogLevel::Info
            },
            format!("游戏进程已退出 (PID: {pid}, Exit Code: {exit_code}, Reason: {exit_reason})"),
        );

        if let Some(hook) = instance
            .post_exit_hook
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let should_run = match instance.post_exit_policy.as_str() {
                "never" => false,
                "on_success" | "on_success_only" => !should_diagnose && !was_manual_stop,
                "on_crash" => should_diagnose,
                _ => true,
            };
            if should_run {
                let hctx = HookEnvContext {
                    instance_id: &inst_id,
                    instance_name: &instance.name,
                    instance_root: &instance_root,
                    game_dir: &game_dir,
                    java_executable: Some(&javaw_used),
                    java_args_joined: instance.extra_jvm_args.as_deref(),
                    exit_code: Some(exit_code),
                    exit_reason: Some(exit_reason),
                };
                let mgr_h = mgr.clone();
                let iid_h = inst_id.clone();
                if let Err(err) = run_lifecycle_hook_checked(
                    "Post-Exit",
                    hook,
                    &hctx,
                    None,
                    Some(30),
                    move |lvl, msg| mgr_h.emit_system_line(&iid_h, lvl, msg),
                )
                .await
                {
                    warn!(instance_id = %inst_id, error = %err, "post_exit_hook failed");
                }
            }
        }

        if should_diagnose {
            let gd_c = game_dir.clone();
            let fbuf_c = forensic_buf.clone();
            let bundle = tokio::task::spawn_blocking(move || {
                let guard = fbuf_c.lock();
                collect_forensic_bundle(
                    &gd_c,
                    exit_code,
                    pid,
                    Some(process_start_wallclock),
                    Some(&guard),
                )
            })
            .await
            .unwrap_or_default();

            let active_tokens = mgr.active_secret_tokens(&inst_id);
            let report = CrashAnalyzerEngine::diagnose_with_tokens(
                &db,
                &instance,
                &game_dir,
                Some(&javaw_used),
                Some(max_mb),
                &bundle,
                active_tokens,
            )
            .await;
            mgr.record_crash_report(report);
        }

        let owner = Uuid::now_v7();
        let applied_res = locks
            .scope_owner(owner, async {
                if let Ok(_g) = locks.try_acquire(&inst_id, "游戏退出后应用延迟变更") {
                    Some(
                        core_storage::apply_pending_mutations(&db, &paths, &inst_id, &game_dir)
                            .await,
                    )
                } else {
                    None
                }
            })
            .await;

        match applied_res {
            Some(Ok(applied)) if applied > 0 => {
                mgr.emit_system_line(
                    &inst_id,
                    LogLevel::Info,
                    format!("游戏已退出，已应用 {applied} 项 Mod 更改"),
                );
            }
            Some(Err(err)) => {
                warn!(
                    instance_id = %inst_id,
                    error = %err,
                    "Failed to apply pending mutations after game exit"
                );
            }
            _ => {}
        }

        // Keep `mgr.active_secrets` retained per `instance_id` (overwritten on next launch)
        // so post-crash `mclo.gs` preview/upload and diagnostic bundle exports remain Layer-1A redacted.
        mgr.running.remove_if(&inst_id, |_, e| e.pid == pid);
        let _ = mgr.lifecycle_tx.send(inst_id.clone());
        exit_done.notify_waiters();
        info!(instance_id = %inst_id, pid, exit_code, exit_reason, "Minecraft process exited");
    });
}
