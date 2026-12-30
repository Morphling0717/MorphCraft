pub mod accumulator;
pub mod node;
pub mod registry;

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::safe_num::SafeJsUint;

pub use accumulator::StreamByteAccumulator;
pub use node::TaskNode;
pub use registry::TaskRegistry;

/// Level-1 worker stack-allocated byte accumulator threshold (64 KiB).
/// Prevents lock contention and atomic cache-line bouncing on small HTTP chunks.
pub const STREAM_ACCUMULATOR_FLUSH_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TaskKind {
    InstallModpack,
    DownloadAssets,
    InstallLoader,
    VerifyFiles,
    P2pSync,
    Generic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub enum TaskStatus {
    Running = 0,
    Paused = 1,
    Canceling = 2,
    Completed = 3,
    Failed = 4,
    Canceled = 5,
}

impl TaskStatus {
    pub fn from_u8(val: u8) -> Self {
        match val {
            0 => Self::Running,
            1 => Self::Paused,
            2 => Self::Canceling,
            3 => Self::Completed,
            4 => Self::Failed,
            _ => Self::Canceled,
        }
    }

    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Canceled)
    }
}

/// Snapshot of a single child subtask inside a parent task tree.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SubtaskSnapshot {
    pub id: u32,
    pub label: String,
    pub status: TaskStatus,
    pub completed_bytes: SafeJsUint,
    pub total_bytes: SafeJsUint,
}

/// Snapshot of a top-level tracked background task sent over 20Hz `Channel<TaskBusFrame>`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TaskSnapshot {
    pub task_id: String,
    pub title: String,
    pub kind: TaskKind,
    pub status: TaskStatus,
    pub message: String,
    pub completed_bytes: SafeJsUint,
    pub total_bytes: SafeJsUint,
    pub completed_units: u32,
    pub total_units: u32,
    pub active_workers: u32,
    pub temp_artifacts_count: u32,
    pub speed_bytes_per_sec: SafeJsUint,
    pub eta_seconds: Option<u32>,
    pub created_at_ms: SafeJsUint,
    pub updated_at_ms: SafeJsUint,
    pub error_message: Option<String>,
    /// Compact preview or full subtask array when requested for Geek Mode virtual list.
    pub subtasks: Vec<SubtaskSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
pub enum TaskBusFrame {
    FullSync {
        seq: SafeJsUint,
        emitted_at_ms: SafeJsUint,
        tasks: Vec<TaskSnapshot>,
    },
    DeltaBatch {
        seq: SafeJsUint,
        emitted_at_ms: SafeJsUint,
        updated: Vec<TaskSnapshot>,
        removed_ids: Vec<String>,
    },
}

pub fn unix_timestamp_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
