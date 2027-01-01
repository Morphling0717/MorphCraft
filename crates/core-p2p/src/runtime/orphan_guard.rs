use std::fs;
use std::path::PathBuf;

use core_types::{ResolvedAppPaths, atomic_write_json, unix_timestamp_ms};
use serde::{Deserialize, Serialize};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveDaemonRecord {
    pub pid: u32,
    pub start_time_sec: u64,
    pub created_at_ms: u64,
}

pub fn active_daemon_record_path(paths: &ResolvedAppPaths) -> PathBuf {
    paths
        .store_dir
        .join("caches")
        .join("p2p")
        .join("active_daemon.json")
}

/// Records the live `easytier-core` daemon `(pid, start_time_sec)` so an abrupt crash/power-loss
/// can be safely self-healed on next launch without ever touching unrelated user processes.
pub fn record_active_daemon_pid(paths: &ResolvedAppPaths, pid: u32) {
    let mut sys = System::new();
    let target = Pid::from_u32(pid);
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[target]),
        true,
        ProcessRefreshKind::nothing(),
    );
    let Some(proc_info) = sys.process(target) else {
        return;
    };
    let rec = ActiveDaemonRecord {
        pid,
        start_time_sec: proc_info.start_time(),
        created_at_ms: unix_timestamp_ms(),
    };
    let path = active_daemon_record_path(paths);
    if let Err(err) = atomic_write_json(&path, &rec) {
        warn!(error = %err, "Failed to persist active P2P daemon PID record");
    }
}

pub fn clear_active_daemon_record(paths: &ResolvedAppPaths) {
    clear_active_daemon_record_if_pid(paths, None);
}

/// Removes `active_daemon.json` ONLY when `expected_pid` matches the recorded PID (or `None`),
/// preventing a tearing-down older daemon from erasing a newly spawned room's PID record.
pub fn clear_active_daemon_record_if_pid(paths: &ResolvedAppPaths, expected_pid: Option<u32>) {
    let path = active_daemon_record_path(paths);
    if let Some(pid) = expected_pid
        && let Ok(raw) = fs::read_to_string(&path)
        && let Ok(rec) = serde_json::from_str::<ActiveDaemonRecord>(&raw)
        && rec.pid != pid
    {
        return;
    }
    let _ = fs::remove_file(path);
}

fn sweep_stale_p2p_session_and_staging_dirs(paths: &ResolvedAppPaths) {
    let p2p_cache = paths.store_dir.join("caches").join("p2p");
    if let Ok(entries) = fs::read_dir(&p2p_cache) {
        for entry in entries.flatten() {
            let fname = entry.file_name();
            let name = fname.to_string_lossy();
            if name.starts_with("session-") || name.ends_with(".zip.part") {
                let p = entry.path();
                if p.is_dir() {
                    let _ = fs::remove_dir_all(p);
                } else {
                    let _ = fs::remove_file(p);
                }
            }
        }
    }
    let staging = paths.store_dir.join("caches").join("p2p_staging");
    if staging.is_dir() {
        let _ = fs::remove_dir_all(staging);
    }
}

/// Startup orphan self-healing: kills a lingering `easytier-core` process ONLY if `pid`,
/// `os_start_time_sec`, and executable name match our recorded daemon, then sweeps stale
/// `session-*` config folders (containing old `easytier.toml` secrets) and `p2p_staging/`.
pub fn cleanup_stale_orphaned_daemons(paths: &ResolvedAppPaths) -> u32 {
    let path = active_daemon_record_path(paths);
    let mut cleaned = 0u32;

    if let Ok(raw) = fs::read_to_string(&path) {
        let mut keep_record = false;
        if let Ok(rec) = serde_json::from_str::<ActiveDaemonRecord>(&raw) {
            let mut sys = System::new();
            let target = Pid::from_u32(rec.pid);
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[target]),
                true,
                ProcessRefreshKind::nothing(),
            );
            if let Some(proc_info) = sys.process(target) {
                let name_lower = proc_info.name().to_string_lossy().to_ascii_lowercase();
                if (rec.start_time_sec == 0
                    || (proc_info.start_time() as i64 - rec.start_time_sec as i64).abs() <= 2)
                    && name_lower.contains("easytier")
                {
                    if proc_info.kill() {
                        cleaned = 1;
                        info!(
                            pid = rec.pid,
                            start_time_sec = rec.start_time_sec,
                            "Cleaned up orphaned easytier-core daemon from prior abrupt exit"
                        );
                    } else {
                        keep_record = true;
                        warn!(
                            pid = rec.pid,
                            "Failed to terminate orphaned easytier-core daemon; retaining active_daemon.json for retry"
                        );
                    }
                }
            }
        }
        if !keep_record {
            let _ = fs::remove_file(&path);
        }
    }

    sweep_stale_p2p_session_and_staging_dirs(paths);
    cleaned
}
