use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use core_types::{
    JS_MAX_SAFE_INTEGER, SafeJsUint, StreamByteAccumulator, TaskBusFrame, TaskKind, TaskRegistry,
    TaskStatus,
};
use tokio::sync::Semaphore;

#[tokio::test]
async fn stress_3000_concurrent_subtasks_aggregate_and_cancel() {
    let registry = TaskRegistry::new();
    let node = registry.create_task("3000 文件并发压测", TaskKind::DownloadAssets, 3000, 0);
    let items: Vec<(u32, String, u64)> = (0..3000)
        .map(|i| (i, format!("asset_{i:04}.dat"), 128 * 1024))
        .collect();
    node.preallocate_subtasks(items);

    let sem = Arc::new(Semaphore::new(64));
    let mut handles = Vec::with_capacity(3000);
    for i in 0..3000usize {
        let sem = sem.clone();
        let node = node.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await.expect("permit");
            node.inc_active_workers();
            node.set_subtask_status(i, TaskStatus::Running);
            let mut acc = StreamByteAccumulator::new(&node, Some(i));
            for _ in 0..8 {
                acc.add(16 * 1024);
            }
            acc.flush();
            node.set_subtask_status(i, TaskStatus::Completed);
            node.inc_completed_units();
            node.dec_active_workers();
        }));
    }
    for h in handles {
        h.await.expect("join");
    }
    node.mark_completed("全部完成");

    let mut seen = HashMap::new();
    let frame = registry.full_sync_frame(true, &mut seen);
    match frame {
        TaskBusFrame::FullSync { seq, tasks, .. } => {
            assert_eq!(seq.get(), 1);
            assert_eq!(tasks.len(), 1);
            assert_eq!(tasks[0].completed_units, 3000);
            assert_eq!(tasks[0].completed_bytes.get(), 3000 * 128 * 1024);
            assert_eq!(tasks[0].subtasks.len(), 3000);
        }
        TaskBusFrame::DeltaBatch { .. } => panic!("expected FullSync"),
    }
    assert!(registry.sample_delta_frame(false, &mut seen).is_none());
}

#[tokio::test]
async fn checkpoint_and_concurrent_resume_never_loses_wakeup() {
    let registry = TaskRegistry::new();
    let node = registry.create_task("Pause/Resume 并发防死锁测试", TaskKind::Generic, 64, 0);

    let mut workers = Vec::with_capacity(32);
    for _ in 0..32 {
        let n = node.clone();
        workers.push(tokio::spawn(async move {
            for _ in 0..80 {
                n.checkpoint().await.expect("checkpoint");
                tokio::task::yield_now().await;
            }
        }));
    }

    let toggler = {
        let n = node.clone();
        tokio::spawn(async move {
            for _ in 0..60 {
                let _ = n.pause();
                tokio::task::yield_now().await;
                let _ = n.resume();
                tokio::task::yield_now().await;
            }
            let _ = n.resume();
        })
    };

    tokio::time::timeout(Duration::from_secs(5), async {
        toggler.await.expect("toggler");
        for w in workers {
            w.await.expect("worker");
        }
    })
    .await
    .expect("pause/resume workers must never deadlock on lost Notify wakeup");
}

#[tokio::test]
async fn accumulator_rollback_and_stall_speed_decay_prevent_inflated_or_frozen_metrics() {
    let registry = TaskRegistry::new();
    let node = registry.create_task(
        "回滚与停滞测速衰减测试",
        TaskKind::DownloadAssets,
        1,
        500_000,
    );
    node.preallocate_subtasks(vec![(0, "big.jar".to_string(), 500_000)]);

    // Simulate 200 KiB downloaded on Mirror A before failing mid-stream (uncommitted Drop auto-rolls back!)
    {
        let mut acc = StreamByteAccumulator::new(&node, Some(0));
        acc.add(100 * 1024);
        acc.add(80 * 1024);
        acc.add(20 * 1024); // pending
        // Dropped without calling `acc.flush()` / `acc.finish()`!
    }
    let snap = node.snapshot(true);
    assert_eq!(snap.completed_bytes.get(), 0);
    assert_eq!(snap.subtasks[0].completed_bytes.get(), 0);

    // Dynamic `add_total_bytes` or `completed_bytes > raw_total_bytes` must NEVER freeze speed at 0 B/s!
    tokio::time::sleep(Duration::from_millis(60)).await;
    node.add_bytes(600_000); // exceeds initial 500_000 total_bytes!
    let overflow_snap = node.snapshot(false);
    assert!(
        overflow_snap.speed_bytes_per_sec.get() > 0,
        "download speed must remain > 0 even when total_bytes dynamically clamps to completed_bytes"
    );
    node.rollback_bytes(600_000);

    // Simulate high-speed burst followed by complete network stall: speed must decay to 0
    tokio::time::sleep(Duration::from_millis(60)).await;
    node.add_bytes(250_000);
    let mut seen = HashMap::new();
    let _ = registry.full_sync_frame(false, &mut seen);
    assert!(node.snapshot(false).speed_bytes_per_sec.get() > 0);

    let mut latest_speed = u64::MAX;
    for _ in 0..16 {
        tokio::time::sleep(Duration::from_millis(760)).await;
        if let Some(TaskBusFrame::DeltaBatch { updated, .. }) =
            registry.sample_delta_frame(false, &mut seen)
            && let Some(u) = updated.first()
        {
            latest_speed = u.speed_bytes_per_sec.get();
        }
        if latest_speed == 0 {
            break;
        }
    }
    assert_eq!(
        latest_speed, 0,
        "stalled download speed must decay to 0 B/s"
    );
    // Once at 0 B/s, idle ticks must emit no more delta frames
    assert!(registry.sample_delta_frame(false, &mut seen).is_none());
}

#[test]
fn request_cancel_terminal_protection_and_safe_js_uint_deser_bounds() {
    let registry = TaskRegistry::new();
    let node = registry.create_task("终态保护测试", TaskKind::Generic, 1, 100);
    node.add_bytes(250);
    let snap = node.snapshot(false);
    assert_eq!(snap.completed_bytes.get(), 250);
    assert_eq!(snap.total_bytes.get(), 250);

    node.mark_completed("已完成");
    assert!(!node.request_cancel());
    node.mark_failed("迟到的失败不应覆盖完成态");
    node.mark_canceled("迟到的取消不应覆盖完成态");
    assert_eq!(node.status(), TaskStatus::Completed);
    assert!(registry.dismiss(&node.task_id).expect("dismiss"));

    for i in 0..220u32 {
        let t = registry.create_task(format!("done-{i}"), TaskKind::Generic, 1, 0);
        t.mark_completed("ok");
    }
    registry.prune_old_terminal_tasks();
    let mut seen = HashMap::new();
    if let TaskBusFrame::FullSync { tasks, .. } = registry.full_sync_frame(false, &mut seen) {
        assert!(tasks.len() <= 200, "got {} tasks", tasks.len());
    }

    // SafeJsUint deserialization rejects values exceeding 2^53 - 1
    let ok: SafeJsUint = serde_json::from_str(&JS_MAX_SAFE_INTEGER.to_string()).unwrap();
    assert_eq!(ok.get(), JS_MAX_SAFE_INTEGER);
    let overflow = (JS_MAX_SAFE_INTEGER + 1).to_string();
    assert!(serde_json::from_str::<SafeJsUint>(&overflow).is_err());
}
