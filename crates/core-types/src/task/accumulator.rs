use crate::task::{STREAM_ACCUMULATOR_FLUSH_BYTES, TaskNode};

/// Level-1 stack-allocated chunk gate (`64 KiB` flush threshold).
/// Tracks cumulative emitted bytes so failed download attempts can roll back cleanly before failover.
pub struct StreamByteAccumulator<'a> {
    node: &'a TaskNode,
    subtask_index: Option<usize>,
    pending: u64,
    flushed_total: u64,
    threshold: u64,
}

impl<'a> StreamByteAccumulator<'a> {
    pub fn new(node: &'a TaskNode, subtask_index: Option<usize>) -> Self {
        Self {
            node,
            subtask_index,
            pending: 0,
            flushed_total: 0,
            threshold: STREAM_ACCUMULATOR_FLUSH_BYTES,
        }
    }

    #[inline]
    pub fn add(&mut self, bytes: u64) {
        self.pending = self.pending.saturating_add(bytes);
        if self.pending >= self.threshold {
            self.flush();
        }
    }

    #[inline]
    pub fn flush(&mut self) {
        if self.pending > 0 {
            let delta = self.pending;
            self.pending = 0;
            self.flushed_total = self.flushed_total.saturating_add(delta);
            if let Some(idx) = self.subtask_index {
                self.node.add_subtask_bytes(idx, delta);
            } else {
                self.node.add_bytes(delta);
            }
        }
    }

    /// Discards any unflushed bytes AND rolls back already-flushed bytes from `TaskNode`
    /// when a stream attempt fails mid-flight and rotates to another mirror.
    #[inline]
    pub fn rollback(&mut self) {
        self.pending = 0;
        if self.flushed_total > 0 {
            let delta = self.flushed_total;
            self.flushed_total = 0;
            if let Some(idx) = self.subtask_index {
                self.node.rollback_subtask_bytes(idx, delta);
            } else {
                self.node.rollback_bytes(delta);
            }
        }
    }
}

impl Drop for StreamByteAccumulator<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}
