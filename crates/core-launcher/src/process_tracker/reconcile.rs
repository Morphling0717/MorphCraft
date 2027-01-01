use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use core_db::{Database, RunningProcessRow};
use core_types::{AppResult, ResolvedAppPaths, unix_timestamp_ms};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::sync::Notify;
use tracing::info;
use uuid::Uuid;

use super::{ActiveProcessEntry, GameProcessManager, resolve_game_dir};
use crate::argfile::sweep_orphaned_argfiles;
use crate::hooks::{HookEnvContext, run_lifecycle_hook_checked};
use crate::log_stream::LogLevel;

impl GameProcessManager {
    /// Reconciles `running_processes` rows persisted before launcher shutdown/restart.
    /// Verifies `|sysinfo.start_time() - recorded| <= 2s` to prevent OS PID reuse false positives.
    pub async fn reconcile_persisted_processes(&self, db: Database, paths: &ResolvedAppPaths) {
        sweep_orphaned_argfiles(&paths.instances_dir);

        let rows = match db.list_running_processes().await {
            Ok(r) => r,
            Err(_) => return,
        };
        if rows.is_empty() {
            return;
        }

        let live_checks: Vec<(RunningProcessRow, bool)> = tokio::task::spawn_blocking(move || {
            let mut sys = System::new();
            let pids: Vec<Pid> = rows.iter().map(|r| Pid::from_u32(r.pid as u32)).collect();
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&pids),
                true,
                ProcessRefreshKind::nothing(),
            );
            rows.into_iter()
                .map(|r| {
                    let pid = Pid::from_u32(r.pid as u32);
                    let alive = sys.process(pid).is_some_and(|p| {
                        let actual = p.start_time() as i64;
                        r.os_start_time_sec == 0 || (actual - r.os_start_time_sec).abs() <= 2
                    });
                    (r, alive)
                })
                .collect()
        })
        .await
        .unwrap_or_default();

        for (row, alive) in live_checks {
            if !alive {
                let _ = db
                    .delete_running_process(row.pid, row.os_start_time_sec)
                    .await;
                if let Ok(Some(inst)) = db.get_instance(&row.instance_id).await {
                    let gdir = resolve_game_dir(paths, &inst);
                    let owner = Uuid::now_v7();
                    let _ = self
                        .locks
                        .scope_owner(owner, async {
                            if let Ok(_g) = self.locks.try_acquire(&inst.id, "应用遗留延迟变更")
                            {
                                let _ = core_storage::apply_pending_mutations(
                                    &db, paths, &inst.id, &gdir,
                                )
                                .await;
                            }
                        })
                        .await;
                }
                continue;
            }

            let inst_id = row.instance_id.clone();
            let pid_u32 = row.pid as u32;
            info!(
                instance_id = %inst_id,
                pid = pid_u32,
                "Re-attached to surviving Minecraft process across restart"
            );

            let inst_opt = db.get_instance(&inst_id).await.ok().flatten();
            let resolved_game_dir = inst_opt.as_ref().map(|inst| resolve_game_dir(paths, inst));
            let exit_done = Arc::new(Notify::new());
            let manual_stop = Arc::new(AtomicBool::new(false));

            self.running.insert(
                inst_id.clone(),
                ActiveProcessEntry {
                    pid: pid_u32,
                    os_start_time_sec: row.os_start_time_sec,
                    started_at_ms: (row.started_at as u64) * 1000,
                    reattached: true,
                    paths: paths.clone(),
                    game_dir: resolved_game_dir.clone(),
                    manual_stop: manual_stop.clone(),
                    exit_done: exit_done.clone(),
                },
            );
            let _ = self.lifecycle_tx.send(inst_id.clone());

            let running_map = self.running.clone();
            let lifecycle_tx = self.lifecycle_tx.clone();
            let locks_clone = self.locks.clone();
            let db_clone = db.clone();
            let paths_clone = paths.clone();
            tokio::spawn(async move {
                let mut last_acc = row.last_accounted_at;
                loop {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    let still_alive = tokio::task::spawn_blocking(move || {
                        let mut sys = System::new();
                        let target = Pid::from_u32(pid_u32);
                        sys.refresh_processes_specifics(
                            ProcessesToUpdate::Some(&[target]),
                            true,
                            ProcessRefreshKind::nothing(),
                        );
                        sys.process(target).is_some_and(|p| {
                            row.os_start_time_sec == 0
                                || (p.start_time() as i64 - row.os_start_time_sec).abs() <= 2
                        })
                    })
                    .await
                    .unwrap_or(false);

                    let now_sec = (unix_timestamp_ms() / 1000) as i64;
                    let delta = (now_sec - last_acc).max(0);
                    if delta > 0 {
                        let _ = db_clone
                            .add_instance_playtime(&inst_id, delta, now_sec * 1000, None)
                            .await;
                        let _ = db_clone
                            .update_running_process_accounted(
                                row.pid,
                                row.os_start_time_sec,
                                now_sec,
                            )
                            .await;
                        last_acc = now_sec;
                    }

                    if !still_alive {
                        let was_manual_stop = manual_stop.load(Ordering::SeqCst);
                        let _ = db_clone
                            .delete_running_process(row.pid, row.os_start_time_sec)
                            .await;
                        let inst_root = paths_clone.instances_dir.join(&inst_id);
                        if let Some(gdir) = resolved_game_dir.as_ref() {
                            let latest_inst = db_clone.get_instance(&inst_id).await.ok().flatten();
                            let policy = latest_inst
                                .as_ref()
                                .map(|i| i.post_exit_policy.clone())
                                .unwrap_or_else(|| "always".to_string());
                            let inst_name = latest_inst
                                .as_ref()
                                .map(|i| i.name.as_str())
                                .unwrap_or(inst_id.as_str());
                            let should_run_hook = match policy.as_str() {
                                "never" | "on_crash" => false,
                                "on_success" | "on_success_only" => !was_manual_stop,
                                _ => true,
                            };
                            let exit_reason = if was_manual_stop { "killed" } else { "normal" };
                            if should_run_hook
                                && let Some(hook) = row
                                    .post_exit_hook
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                            {
                                let hctx = HookEnvContext {
                                    instance_id: &inst_id,
                                    instance_name: inst_name,
                                    instance_root: &inst_root,
                                    game_dir: gdir,
                                    java_executable: None,
                                    java_args_joined: None,
                                    exit_code: Some(0),
                                    exit_reason: Some(exit_reason),
                                };
                                let _ = run_lifecycle_hook_checked(
                                    "Post-Exit",
                                    hook,
                                    &hctx,
                                    None,
                                    Some(30),
                                    |_, _| {},
                                )
                                .await;
                            }
                            let owner = Uuid::now_v7();
                            let _ = locks_clone
                                .scope_owner(owner, async {
                                    if let Ok(_g) =
                                        locks_clone.try_acquire(&inst_id, "退出后应用延迟变更")
                                    {
                                        let _ = core_storage::apply_pending_mutations(
                                            &db_clone,
                                            &paths_clone,
                                            &inst_id,
                                            gdir,
                                        )
                                        .await;
                                    }
                                })
                                .await;
                        }
                        let inst_root_clean = inst_root;
                        let _ = tokio::task::spawn_blocking(move || {
                            if let Ok(entries) = std::fs::read_dir(&inst_root_clean) {
                                for e in entries.flatten() {
                                    let p = e.path();
                                    if p.is_dir()
                                        && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                                            n.starts_with("natives-")
                                                && !n.starts_with("natives-cache-")
                                        })
                                    {
                                        let _ = std::fs::remove_dir_all(p);
                                    }
                                }
                            }
                        })
                        .await;
                        running_map.remove_if(&inst_id, |_, e| e.pid == pid_u32);
                        let _ = lifecycle_tx.send(inst_id.clone());
                        exit_done.notify_waiters();
                        break;
                    }
                }
            });
        }
    }

    /// Terminates a running game process by `instance_id` (works even for re-attached processes).
    /// Sends the OS kill signal and awaits the single lifecycle guardian's `exit_done` notification
    /// (up to 5s) so exit cleanup and `apply_pending_mutations` execute strictly ONCE.
    pub async fn stop_instance(&self, db: &Database, instance_id: &str) -> AppResult<bool> {
        let Some(entry) = self.running.get(instance_id) else {
            return Ok(false);
        };
        let pid_u32 = entry.pid;
        let expected_start = entry.os_start_time_sec;
        let is_reattached = entry.reattached;
        let entry_paths = entry.paths.clone();
        let entry_game_dir = entry.game_dir.clone();
        entry.manual_stop.store(true, Ordering::SeqCst);
        let exit_done = entry.exit_done.clone();
        drop(entry);

        let notified = exit_done.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();

        let (killed, already_gone) = tokio::task::spawn_blocking(move || {
            let mut sys = System::new();
            let pid = Pid::from_u32(pid_u32);
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing(),
            );
            match sys.process(pid) {
                Some(proc_ref)
                    if expected_start == 0
                        || (proc_ref.start_time() as i64 - expected_start).abs() <= 2 =>
                {
                    (proc_ref.kill(), false)
                }
                _ => (false, true),
            }
        })
        .await
        .unwrap_or((false, false));

        if killed || already_gone {
            self.emit_system_line(
                instance_id,
                LogLevel::Warn,
                format!("已发送停止信号至游戏进程 (PID: {pid_u32})"),
            );

            if tokio::time::timeout(Duration::from_secs(5), notified)
                .await
                .is_ok()
                && !is_reattached
            {
                return Ok(killed);
            }
            if is_reattached && !self.running.contains_key(instance_id) {
                return Ok(killed);
            }

            let removed = self
                .running
                .remove_if(instance_id, |_, e| e.pid == pid_u32)
                .is_some();
            if removed {
                let _ = self.lifecycle_tx.send(instance_id.to_string());
                let _ = db
                    .delete_running_process(i64::from(pid_u32), expected_start)
                    .await;
                if let Some(gdir) = entry_game_dir {
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    let owner = Uuid::now_v7();
                    let applied = self
                        .locks
                        .scope_owner(owner, async {
                            if let Ok(_g) =
                                self.locks.try_acquire(instance_id, "停止后应用延迟变更")
                            {
                                core_storage::apply_pending_mutations(
                                    db,
                                    &entry_paths,
                                    instance_id,
                                    &gdir,
                                )
                                .await
                                .unwrap_or(0)
                            } else {
                                0
                            }
                        })
                        .await;
                    if applied > 0 {
                        self.emit_system_line(
                            instance_id,
                            LogLevel::Info,
                            format!("游戏已停止，已应用 {applied} 项 Mod 更改"),
                        );
                    }
                }
            }
        }

        Ok(killed)
    }
}

pub(super) async fn query_os_process_start_time(pid: u32) -> Option<i64> {
    if pid == 0 {
        return None;
    }
    tokio::task::spawn_blocking(move || {
        let mut sys = System::new();
        let p = Pid::from_u32(pid);
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[p]),
            true,
            ProcessRefreshKind::nothing(),
        );
        sys.process(p).map(|pr| pr.start_time() as i64)
    })
    .await
    .ok()
    .flatten()
}
