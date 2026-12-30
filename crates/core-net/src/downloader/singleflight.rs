use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use core_types::{AppError, AppResult, StreamByteAccumulator, TaskNode};
use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use tokio::sync::broadcast;

use super::NetClient;
use super::types::DownloadRequest;
use super::verify::verify_file_matches_async;

#[derive(Debug, Clone)]
pub(super) enum SingleflightOutcome {
    Succeeded,
    Canceled,
    Failed(String),
}

pub(super) struct SingleflightLeaderGuard {
    map: Arc<DashMap<PathBuf, broadcast::Sender<SingleflightOutcome>>>,
    key: PathBuf,
    tx: broadcast::Sender<SingleflightOutcome>,
    outcome: Option<SingleflightOutcome>,
}

impl SingleflightLeaderGuard {
    fn finish(mut self, outcome: SingleflightOutcome) {
        self.outcome = Some(outcome);
    }
}

impl Drop for SingleflightLeaderGuard {
    fn drop(&mut self) {
        self.map
            .remove_if(&self.key, |_, existing| existing.same_channel(&self.tx));
        let final_outcome = self.outcome.take().unwrap_or(SingleflightOutcome::Canceled);
        let _ = self.tx.send(final_outcome);
    }
}

pub(super) fn normalize_singleflight_key(path: &Path) -> PathBuf {
    let base = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut normalized = PathBuf::new();
    for comp in base.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    #[cfg(windows)]
    {
        let s = normalized.to_string_lossy();
        let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
        PathBuf::from(stripped.replace('/', "\\").to_ascii_lowercase())
    }
    #[cfg(not(windows))]
    {
        normalized
    }
}

impl NetClient {
    /// Downloads a file with cancellation-safe Singleflight deduplication, existing-file hash
    /// short-circuit, `x-bmclapi-hash` 302 shortcut + stream binding, `<= 2 MiB` in-memory fast
    /// path, `StallGuard`, and hash-verified multi-source failover.
    pub async fn download_file(
        &self,
        req: &DownloadRequest,
        progress: Option<(&TaskNode, Option<usize>)>,
    ) -> AppResult<PathBuf> {
        let key = normalize_singleflight_key(&req.destination);

        loop {
            if let Some((node, _)) = progress {
                node.checkpoint().await?;
            }

            // 0. Fast-path: destination already exists with matching explicit hash
            if req.expected_hash.is_some()
                && req.destination.is_file()
                && verify_file_matches_async(&req.destination, req.expected_hash.as_ref()).await?
            {
                if let Some((node, sub_idx)) = progress
                    && let Ok(meta) = fs::metadata(&req.destination)
                {
                    let mut acc = StreamByteAccumulator::new(node, sub_idx);
                    acc.add(meta.len());
                    acc.flush();
                }
                return Ok(req.destination.clone());
            }

            enum SlotAction {
                Leader(SingleflightLeaderGuard),
                Follower(broadcast::Receiver<SingleflightOutcome>),
            }

            // 1. Atomic Singleflight election via `DashMap::entry`
            let action = match self.inflight.entry(key.clone()) {
                Entry::Occupied(occ) => SlotAction::Follower(occ.get().subscribe()),
                Entry::Vacant(vac) => {
                    let (tx, _rx) = broadcast::channel(4);
                    vac.insert(tx.clone());
                    SlotAction::Leader(SingleflightLeaderGuard {
                        map: self.inflight.clone(),
                        key: key.clone(),
                        tx,
                        outcome: None,
                    })
                }
            };

            match action {
                SlotAction::Follower(mut rx) => {
                    let recv_res = if let Some((node, _)) = progress {
                        let cancel = node.cancel_token();
                        tokio::select! {
                            biased;
                            () = cancel.cancelled() => return Err(AppError::Canceled),
                            res = rx.recv() => res,
                        }
                    } else {
                        rx.recv().await
                    };

                    match recv_res {
                        Ok(SingleflightOutcome::Succeeded) => {
                            if let Some(exp) = req.expected_hash.as_ref()
                                && !verify_file_matches_async(&req.destination, Some(exp)).await?
                            {
                                continue;
                            }
                            if let Some((node, sub_idx)) = progress
                                && let Ok(meta) = fs::metadata(&req.destination)
                            {
                                let mut acc = StreamByteAccumulator::new(node, sub_idx);
                                acc.add(meta.len());
                                acc.flush();
                            }
                            return Ok(req.destination.clone());
                        }
                        Ok(SingleflightOutcome::Canceled) | Err(_) => {
                            continue;
                        }
                        Ok(SingleflightOutcome::Failed(msg)) => {
                            return Err(AppError::Network {
                                context: format!("下载文件 ({})", req.destination.display()),
                                detail: msg,
                            });
                        }
                    }
                }
                SlotAction::Leader(guard) => {
                    let outcome = self.download_file_inner(req, progress).await;
                    match &outcome {
                        Ok(_) => guard.finish(SingleflightOutcome::Succeeded),
                        Err(AppError::Canceled) => guard.finish(SingleflightOutcome::Canceled),
                        Err(err) => guard.finish(SingleflightOutcome::Failed(err.to_string())),
                    }
                    return outcome;
                }
            }
        }
    }
}
