use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime};

use core_db::{CasBlobRow, Database};
use core_storage::{ingest_file_into_cas_with_provenance, parse_archive_metadata};
use core_types::{AppError, ResolvedAppPaths, SafeJsUint};
use dashmap::DashMap;
use md5::{Digest as _, Md5};
use parking_lot::{Mutex, RwLock};
use sha1::Sha1;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::models::{BlockedDownloadSessionDto, BlockedModItemDto};

use super::session_registry::COMPLETED_SESSION_RETENTION;
use super::{
    BlockedCaptureCallback, BlockedFileSpec, BlockedSessionChangeHook, is_browser_temp_download,
    valid_hex_hash,
};

const MAX_WATCH_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_CALLBACK_CONSECUTIVE_ERRORS: u8 = 3;

pub(super) struct TrackedBlockedEntry {
    pub(super) spec: BlockedFileSpec,
    pub(super) in_flight: bool,
    pub(super) consecutive_cb_errors: u8,
    pub(super) captured_blob: Option<CasBlobRow>,
    pub(super) captured_path: Option<String>,
    pub(super) status_message: String,
}

pub(super) struct StabilityRetryState {
    attempts: u8,
    next_probe_at: Instant,
    last_len: u64,
}

pub(super) struct BlockedSessionInner {
    pub(super) session_id: String,
    pub(super) instance_id: Option<String>,
    pub(super) watched_dirs: Vec<PathBuf>,
    pub(super) started_at: Instant,
    pub(super) finished_at: Mutex<Option<Instant>>,
    pub(super) entries: Mutex<Vec<TrackedBlockedEntry>>,
    pub(super) retry_states: Mutex<HashMap<PathBuf, StabilityRetryState>>,
    pub(super) verified_paths: Mutex<HashMap<PathBuf, (u64, Option<SystemTime>)>>,
    pub(super) cancel: CancellationToken,
    pub(super) notify: Notify,
    pub(super) db: Database,
    pub(super) paths: ResolvedAppPaths,
    pub(super) on_capture: Option<BlockedCaptureCallback>,
    pub(super) on_change: Arc<RwLock<Option<BlockedSessionChangeHook>>>,
}

struct InFlightGuard<'a> {
    entries: &'a Mutex<Vec<TrackedBlockedEntry>>,
    idx: usize,
    active: bool,
}

impl InFlightGuard<'_> {
    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let mut entries = self.entries.lock();
            if let Some(e) = entries.get_mut(self.idx) {
                e.in_flight = false;
            }
        }
    }
}

impl BlockedSessionInner {
    pub(super) fn snapshot_dto(&self) -> BlockedDownloadSessionDto {
        let entries = self.entries.lock();
        let mut completed = 0u32;
        let items: Vec<BlockedModItemDto> = entries
            .iter()
            .map(|e| {
                let cap = e.captured_blob.is_some();
                if cap {
                    completed += 1;
                }
                BlockedModItemDto {
                    key: e.spec.key.clone(),
                    project_id: e.spec.project_id.clone(),
                    file_id: e.spec.file_id.clone(),
                    file_name: e.spec.file_name.clone(),
                    expected_size: SafeJsUint::new_saturating(e.spec.expected_size),
                    expected_sha1: e.spec.expected_sha1.clone(),
                    expected_md5: e.spec.expected_md5.clone(),
                    download_page_url: e.spec.download_page_url.clone(),
                    captured: cap,
                    captured_path: e.captured_path.clone(),
                    status_message: e.status_message.clone(),
                }
            })
            .collect();
        let total = items.len() as u32;
        BlockedDownloadSessionDto {
            session_id: self.session_id.clone(),
            instance_id: self.instance_id.clone(),
            watched_dirs: self
                .watched_dirs
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
            items,
            completed_count: completed,
            total_count: total,
            all_captured: total > 0 && completed == total,
            canceled: self.cancel.is_cancelled(),
        }
    }

    pub(super) fn all_done(&self) -> bool {
        let entries = self.entries.lock();
        !entries.is_empty() && entries.iter().all(|e| e.captured_blob.is_some())
    }

    pub(super) fn emit_change(&self) {
        if let Some(hook) = self.on_change.read().clone() {
            hook(self.snapshot_dto());
        }
    }

    pub(super) fn emit_change_with_dto(&self, dto: &BlockedDownloadSessionDto) {
        if let Some(hook) = self.on_change.read().clone() {
            hook(dto.clone());
        }
    }

    async fn target_instance_still_exists(&self) -> bool {
        let Some(inst_id) = self.instance_id.as_deref() else {
            return true;
        };
        match self.db.get_instance(inst_id).await {
            Ok(Some(_)) => true,
            Ok(None) => false,
            Err(_) => true,
        }
    }

    pub(super) async fn run_watch_loop(
        self: Arc<Self>,
        registry_sessions: Weak<DashMap<String, Arc<BlockedSessionInner>>>,
    ) {
        let mut interval = tokio::time::interval(Duration::from_millis(400));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                () = self.cancel.cancelled() => {
                    debug!(session_id = %self.session_id, "Blocked download watcher canceled");
                    break;
                }
                _ = interval.tick() => {
                    if self.all_done() {
                        info!(session_id = %self.session_id, "All CurseForge blocked files captured; stopping watcher");
                        break;
                    }
                    if self.started_at.elapsed() >= MAX_WATCH_TTL {
                        warn!(session_id = %self.session_id, "Blocked download watcher hit 30-minute TTL; auto-stopping");
                        self.cancel.cancel();
                        break;
                    }
                    if !self.target_instance_still_exists().await {
                        info!(
                            session_id = %self.session_id,
                            instance_id = ?self.instance_id,
                            "Target instance was deleted; self-terminating blocked download watcher"
                        );
                        self.cancel.cancel();
                        break;
                    }
                    self.scan_watched_dirs().await;
                    if self.all_done() {
                        info!(session_id = %self.session_id, "All CurseForge blocked files captured; stopping watcher");
                        break;
                    }
                }
            }
        }
        *self.finished_at.lock() = Some(Instant::now());
        self.notify.notify_waiters();
        self.emit_change();

        tokio::time::sleep(COMPLETED_SESSION_RETENTION).await;
        if let Some(map) = registry_sessions.upgrade() {
            map.remove(&self.session_id);
        }
    }

    async fn scan_watched_dirs(&self) {
        let dirs = self.watched_dirs.clone();
        let candidates = tokio::task::spawn_blocking(move || {
            let mut found = Vec::new();
            for dir in dirs {
                let Ok(read_dir) = fs::read_dir(&dir) else {
                    continue;
                };
                for entry in read_dir.flatten() {
                    let path = entry.path();
                    if is_browser_temp_download(&path) {
                        continue;
                    }
                    let lower_name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if !(lower_name.ends_with(".jar")
                        || lower_name.ends_with(".zip")
                        || lower_name.ends_with(".litemod"))
                    {
                        continue;
                    }
                    if path.is_file() {
                        found.push(path);
                    }
                }
            }
            found
        })
        .await
        .unwrap_or_default();

        for path in candidates {
            if self.cancel.is_cancelled() || self.all_done() {
                return;
            }
            let _ = self.inspect_candidate_path(&path, false).await;
        }
    }

    pub(super) async fn inspect_candidate_path(&self, path: &Path, manual_drop: bool) -> bool {
        if !path.is_file() || is_browser_temp_download(path) {
            return false;
        }

        let Ok(meta) = fs::metadata(path) else {
            return false;
        };
        let actual_size = meta.len();
        if actual_size == 0 {
            return false;
        }
        let mtime = meta.modified().ok();
        let file_sig = (actual_size, mtime);

        if !manual_drop
            && self
                .verified_paths
                .lock()
                .get(path)
                .is_some_and(|prev| *prev == file_sig)
        {
            return false;
        }

        const MAX_UNKNOWN_SIZE_AUTO_PROBE_BYTES: u64 = 512 * 1024 * 1024;
        let candidate_indices: Vec<usize> = {
            let entries = self.entries.lock();
            entries
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    e.captured_blob.is_none()
                        && !e.in_flight
                        && (manual_drop
                            || e.consecutive_cb_errors < MAX_CALLBACK_CONSECUTIVE_ERRORS)
                        && (e.spec.expected_size == actual_size
                            || (e.spec.expected_size == 0
                                && (manual_drop
                                    || actual_size <= MAX_UNKNOWN_SIZE_AUTO_PROBE_BYTES)))
                })
                .map(|(idx, _)| idx)
                .collect()
        };

        if candidate_indices.is_empty() {
            return false;
        }

        if !manual_drop {
            let retries = self.retry_states.lock();
            if let Some(st) = retries.get(path)
                && Instant::now() < st.next_probe_at
            {
                return false;
            }
        }

        let path_owned = path.to_path_buf();
        let probe_res = tokio::task::spawn_blocking(move || probe_file_hashes_safe(&path_owned))
            .await
            .unwrap_or_else(|e| Err(ProbeFailure::Fatal(e.to_string())));

        match probe_res {
            Ok((sha1, md5, murmur2, stable_size)) => {
                if stable_size != actual_size {
                    self.schedule_stability_retry(path, stable_size, file_sig);
                    return false;
                }

                let claimed = {
                    let mut entries = self.entries.lock();
                    let found = candidate_indices.into_iter().find(|&idx| {
                        let e = &entries[idx];
                        if e.captured_blob.is_some() || e.in_flight {
                            return false;
                        }
                        let spec = &e.spec;
                        if let Some(exp_sha1) = valid_hex_hash(spec.expected_sha1.as_deref(), 40) {
                            return sha1.eq_ignore_ascii_case(&exp_sha1);
                        }
                        if let Some(exp_md5) = valid_hex_hash(spec.expected_md5.as_deref(), 32) {
                            return md5.eq_ignore_ascii_case(&exp_md5);
                        }
                        if let Some(exp_m2) = spec.murmur2 {
                            return murmur2 == exp_m2
                                && (spec.expected_size == 0 || spec.expected_size == stable_size);
                        }
                        false
                    });
                    if let Some(idx) = found {
                        entries[idx].in_flight = true;
                        Some((idx, entries[idx].spec.clone()))
                    } else {
                        None
                    }
                };

                let Some((idx, spec)) = claimed else {
                    self.verified_paths
                        .lock()
                        .insert(path.to_path_buf(), file_sig);
                    self.retry_states.lock().remove(path);
                    return false;
                };

                let mut in_flight_guard = InFlightGuard {
                    entries: &self.entries,
                    idx,
                    active: true,
                };

                if !self.target_instance_still_exists().await {
                    self.cancel.cancel();
                    return false;
                }

                let path_for_parse = path.to_path_buf();
                let fname_for_parse = spec.file_name.clone();
                let parsed = tokio::task::spawn_blocking(move || {
                    parse_archive_metadata(&path_for_parse, &fname_for_parse)
                        .map(|(_, meta)| meta)
                        .unwrap_or_default()
                })
                .await
                .unwrap_or_default();
                match ingest_file_into_cas_with_provenance(
                    &self.db,
                    &self.paths,
                    path,
                    parsed,
                    "curseforge",
                    Some(&spec.project_id),
                    Some(&spec.file_id),
                )
                .await
                {
                    Ok((blob, _)) => {
                        if let Some(cb) = &self.on_capture
                            && let Err(err) = cb(spec.clone(), blob.clone()).await
                        {
                            warn!(
                                file_name = %spec.file_name,
                                error = %err,
                                "Blocked file post-capture materialization failed"
                            );
                            if !self.target_instance_still_exists().await {
                                self.cancel.cancel();
                                return false;
                            }
                            let is_busy = matches!(err, AppError::InstanceBusy { .. });
                            {
                                let mut entries = self.entries.lock();
                                if is_busy {
                                    entries[idx].status_message =
                                        "目标版本正忙，稍后自动重试导入...".to_string();
                                } else {
                                    entries[idx].consecutive_cb_errors =
                                        entries[idx].consecutive_cb_errors.saturating_add(1);
                                    entries[idx].status_message = format!("导入失败: {err}");
                                }
                            }
                            self.schedule_stability_retry(path, stable_size, file_sig);
                            self.emit_change();
                            return false;
                        }

                        {
                            let mut entries = self.entries.lock();
                            entries[idx].in_flight = false;
                            entries[idx].consecutive_cb_errors = 0;
                            entries[idx].captured_blob = Some(blob);
                            entries[idx].captured_path = Some(path.display().to_string());
                            entries[idx].status_message = "已导入".to_string();
                        }
                        in_flight_guard.disarm();
                        self.verified_paths
                            .lock()
                            .insert(path.to_path_buf(), file_sig);
                        self.retry_states.lock().remove(path);
                        self.notify.notify_waiters();
                        self.emit_change();
                        true
                    }
                    Err(err) => {
                        warn!(path = %path.display(), error = %err, "Failed ingesting captured blocked file");
                        self.schedule_stability_retry(path, stable_size, file_sig);
                        false
                    }
                }
            }
            Err(ProbeFailure::TransientLock) => {
                let exhausted = self.schedule_stability_retry(path, actual_size, file_sig);
                if !exhausted {
                    let mut entries = self.entries.lock();
                    for idx in candidate_indices {
                        if entries[idx].captured_blob.is_none() {
                            entries[idx].status_message =
                                "检测到新文件正在写入或杀软扫描中，自动退避重试...".to_string();
                        }
                    }
                }
                false
            }
            Err(ProbeFailure::Fatal(msg)) => {
                debug!(path = %path.display(), error = %msg, "Skipped unreadable candidate");
                false
            }
        }
    }

    fn schedule_stability_retry(
        &self,
        path: &Path,
        observed_len: u64,
        file_sig: (u64, Option<SystemTime>),
    ) -> bool {
        const BACKOFF_MS: [u64; 12] = [
            150, 300, 600, 1200, 2000, 2000, 2000, 2000, 2000, 2000, 2000, 2000,
        ];
        let mut retries = self.retry_states.lock();
        let state = retries
            .entry(path.to_path_buf())
            .or_insert_with(|| StabilityRetryState {
                attempts: 0,
                next_probe_at: Instant::now(),
                last_len: observed_len,
            });
        state.last_len = observed_len;
        if (state.attempts as usize) >= BACKOFF_MS.len() {
            retries.remove(path);
            self.verified_paths
                .lock()
                .insert(path.to_path_buf(), file_sig);
            return true;
        }
        let delay = BACKOFF_MS[state.attempts as usize];
        state.attempts += 1;
        state.next_probe_at = Instant::now() + Duration::from_millis(delay);
        false
    }
}

enum ProbeFailure {
    TransientLock,
    Fatal(String),
}

fn probe_file_hashes_safe(path: &Path) -> Result<(String, String, u32, u64), ProbeFailure> {
    let mut sha1 = Sha1::new();
    let mut md5 = Md5::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    let mut non_ws_len = 0u64;

    let mut file = File::open(path).map_err(|e| classify_io_err(&e))?;
    loop {
        let n = file.read(&mut buf).map_err(|e| classify_io_err(&e))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        sha1.update(&buf[..n]);
        md5.update(&buf[..n]);
        non_ws_len += buf[..n]
            .iter()
            .filter(|&&b| !matches!(b, 9 | 10 | 13 | 32))
            .count() as u64;
    }

    file.seek(SeekFrom::Start(0))
        .map_err(|e| classify_io_err(&e))?;
    let mut murmur2 = core_storage::CfMurmur2Hasher::new(non_ws_len as u32);
    let mut pass2_total = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|e| classify_io_err(&e))?;
        if n == 0 {
            break;
        }
        pass2_total += n as u64;
        murmur2.update(&buf[..n]);
    }

    let final_meta_len = file.metadata().map(|m| m.len()).unwrap_or(total);
    if final_meta_len != total || pass2_total != total {
        return Err(ProbeFailure::TransientLock);
    }

    Ok((
        hex::encode(sha1.finalize()),
        hex::encode(md5.finalize()),
        murmur2.finalize(),
        total,
    ))
}

fn classify_io_err(e: &std::io::Error) -> ProbeFailure {
    if matches!(e.raw_os_error(), Some(32 | 33)) || e.kind() == std::io::ErrorKind::PermissionDenied
    {
        ProbeFailure::TransientLock
    } else {
        ProbeFailure::Fatal(e.to_string())
    }
}
