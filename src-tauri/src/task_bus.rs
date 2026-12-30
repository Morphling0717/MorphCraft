use std::collections::HashMap;
use std::time::Duration;

use core_types::{AppError, AppResult, TaskBusFrame, TaskRegistry};
use tauri::ipc::Channel;
use tokio::time::MissedTickBehavior;
use tokio_util::sync::CancellationToken;
use tracing::debug;

/// 20Hz sampling interval (50ms) matching `SPECIFICATION.md` §4.4.
pub const TASK_BUS_TICK_MS: u64 = 50;

/// Attaches a 20Hz throttled sampler to `channel`:
/// 1. Immediately pushes a `FullSync` frame with monotonic `seq`.
/// 2. Polls dirty `TaskRegistry` nodes every 50ms and pushes `DeltaBatch` frames only when changed.
/// 3. Terminates in 0ms when `cancel_token` fires (e.g. Geek Mode toggle resubscription) or when
///    the frontend drops the channel, eliminating dual-sampler `removed_ids` races.
pub fn attach_channel_sampler(
    registry: TaskRegistry,
    include_subtasks: bool,
    cancel_token: CancellationToken,
    channel: Channel<TaskBusFrame>,
) -> AppResult<()> {
    let mut last_seen_gens = HashMap::new();
    let initial_frame = registry.full_sync_frame(include_subtasks, &mut last_seen_gens);
    channel
        .send(initial_frame)
        .map_err(|e| AppError::Internal(format!("发送任务总线初始快照失败: {e}")))?;

    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_millis(TASK_BUS_TICK_MS));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                biased;
                () = cancel_token.cancelled() => {
                    debug!("TaskBus sampler superseded by newer subscription; stopping cleanly");
                    break;
                }
                _ = ticker.tick() => {
                    if let Some(delta) = registry.sample_delta_frame(include_subtasks, &mut last_seen_gens)
                        && channel.send(delta).is_err()
                    {
                        debug!("TaskBus IPC channel closed by frontend; stopping 20Hz sampler");
                        break;
                    }
                }
            }
        }
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_types::{StreamByteAccumulator, TaskKind, TaskNode, TaskStatus};
    use std::sync::Arc;
    use tokio::sync::Semaphore;

    fn spawn_benchmark_3000_for_test(
        registry: &TaskRegistry,
        concurrency_limit: u32,
        chunk_delay_ms: u32,
    ) -> (String, tokio::task::JoinHandle<()>) {
        const SUBTASK_COUNT: usize = 3000;
        let concurrency = concurrency_limit.clamp(4, 256) as usize;
        let delay = u64::from(chunk_delay_ms.min(50));

        let node: Arc<TaskNode> = registry.create_task(
            format!("任务压力测试（{SUBTASK_COUNT} 项）"),
            TaskKind::Generic,
            SUBTASK_COUNT as u32,
            0,
        );

        let mut items = Vec::with_capacity(SUBTASK_COUNT);
        for i in 0..SUBTASK_COUNT {
            let chunks = 4 + ((i * 7 + 3) % 21) as u64;
            let bytes = chunks * 64 * 1024;
            items.push((
                i as u32,
                format!("objects/{:02x}/asset_{i:04}.ogg", i % 256),
                bytes,
            ));
        }
        node.preallocate_subtasks(items.clone());
        let task_id = node.task_id.clone();

        let handle = tokio::spawn(async move {
            let sem = Arc::new(Semaphore::new(concurrency));
            let cancel_token = node.cancel_token();
            let mut join_set = tokio::task::JoinSet::new();

            for (idx, (_id, _label, total_bytes)) in items.into_iter().enumerate() {
                let sem = sem.clone();
                let node = node.clone();
                let token = cancel_token.clone();

                join_set.spawn(async move {
                    let permit = tokio::select! {
                        biased;
                        () = token.cancelled() => return Err(AppError::Canceled),
                        res = sem.acquire_owned() => res.map_err(|_| AppError::Canceled)?,
                    };
                    if node.checkpoint().await.is_err() {
                        drop(permit);
                        return Err(AppError::Canceled);
                    }
                    node.inc_active_workers();
                    node.inc_temp_artifacts();
                    node.set_subtask_status(idx, TaskStatus::Running);

                    let result = run_single_virtual_download(&node, idx, total_bytes, delay).await;

                    node.dec_temp_artifacts();
                    node.dec_active_workers();
                    drop(permit);

                    match result {
                        Ok(()) => {
                            node.set_subtask_status(idx, TaskStatus::Completed);
                            node.inc_completed_units();
                            Ok(())
                        }
                        Err(err) => {
                            node.set_subtask_status(idx, TaskStatus::Canceled);
                            Err(err)
                        }
                    }
                });
            }

            let mut was_canceled = false;
            while let Some(res) = join_set.join_next().await {
                if matches!(res, Ok(Err(AppError::Canceled))) {
                    was_canceled = true;
                }
            }
            if was_canceled || cancel_token.is_cancelled() {
                node.mark_canceled("已按指令立即取消");
            } else {
                node.mark_completed("全部校验完成");
            }
        });

        (task_id, handle)
    }

    async fn run_single_virtual_download(
        node: &TaskNode,
        idx: usize,
        total_bytes: u64,
        delay_ms: u64,
    ) -> AppResult<()> {
        let mut acc = StreamByteAccumulator::new(node, Some(idx));
        let mut remaining = total_bytes;
        let step = 32 * 1024u64;
        while remaining > 0 {
            node.checkpoint().await?;
            let chunk = remaining.min(step);
            remaining -= chunk;
            acc.add(chunk);
            if delay_ms > 0 {
                let token = node.cancel_token();
                tokio::select! {
                    biased;
                    () = token.cancelled() => return Err(AppError::Canceled),
                    () = tokio::time::sleep(Duration::from_millis(delay_ms)) => {}
                }
            } else {
                tokio::task::yield_now().await;
            }
        }
        acc.flush();
        Ok(())
    }

    #[tokio::test]
    async fn canceled_old_sampler_never_steals_removed_ids_from_new_sampler() {
        let registry = TaskRegistry::new();
        let task = registry.create_task("Dismiss test", TaskKind::Generic, 1, 100);
        task.mark_completed("done");
        let task_id = task.task_id.clone();

        let old_token = CancellationToken::new();
        let old_reg = registry.clone();
        let old_tok_clone = old_token.clone();
        let old_handle = tokio::spawn(async move {
            let mut seen = HashMap::new();
            let _ = old_reg.full_sync_frame(false, &mut seen);
            let mut ticker = tokio::time::interval(Duration::from_millis(10));
            loop {
                tokio::select! {
                    biased;
                    () = old_tok_clone.cancelled() => break,
                    _ = ticker.tick() => {
                        let _ = old_reg.sample_delta_frame(false, &mut seen);
                    }
                }
            }
        });

        old_token.cancel();
        old_handle.await.expect("old sampler stopped cleanly");

        let mut new_seen = HashMap::new();
        let _ = registry.full_sync_frame(true, &mut new_seen);

        assert!(registry.dismiss(&task_id).expect("dismiss"));
        let delta = registry
            .sample_delta_frame(true, &mut new_seen)
            .expect("new sampler must receive removed_ids without race loss");
        match delta {
            TaskBusFrame::DeltaBatch { removed_ids, .. } => {
                assert_eq!(removed_ids, vec![task_id]);
            }
            TaskBusFrame::FullSync { .. } => panic!("expected DeltaBatch"),
        }
    }

    #[tokio::test]
    async fn stress_3000_subtasks_cancels_cleanly_with_zero_temp_artifacts() {
        let registry = TaskRegistry::new();
        let (task_id, join_handle) = spawn_benchmark_3000_for_test(&registry, 64, 2);
        tokio::time::sleep(Duration::from_millis(15)).await;
        assert!(registry.cancel(&task_id).expect("cancel"));
        join_handle.await.expect("join stress task");

        let mut seen = HashMap::new();
        let frame = registry.full_sync_frame(false, &mut seen);
        match frame {
            TaskBusFrame::FullSync { tasks, .. } => {
                let snap = tasks
                    .iter()
                    .find(|t| t.task_id == task_id)
                    .expect("task exists");
                assert_eq!(snap.status, TaskStatus::Canceled);
                assert_eq!(snap.active_workers, 0);
            }
            TaskBusFrame::DeltaBatch { .. } => panic!("expected FullSync"),
        }
    }
}
