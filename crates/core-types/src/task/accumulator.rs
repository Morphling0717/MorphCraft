use crate::task::{STREAM_ACCUMULATOR_FLUSH_BYTES, TaskNode};

/// Level-1 stack-allocated chunk gate (`64 KiB` flush threshold).
/// Tracks cumulative emitted bytes so failed or cancelled download attempts automatically
/// roll back uncommitted bytes on drop unless explicitly committed via `flush()` / `finish()`.
pub struct StreamByteAccumulator<'a> {
    node: &'a TaskNode,
    subtask_index: Option<usize>,
    pending: u64,
    flushed_total: u64,
    threshold: u64,
    committed: bool,
}

impl<'a> StreamByteAccumulator<'a> {
    pub fn new(node: &'a TaskNode, subtask_index: Option<usize>) -> Self {
        Self {
            node,
            subtask_index,
            pending: 0,
            flushed_total: 0,
            threshold: STREAM_ACCUMULATOR_FLUSH_BYTES,
            committed: false,
        }
    }

    #[inline]
    pub fn add(&mut self, bytes: u64) {
        self.committed = false;
        self.pending = self.pending.saturating_add(bytes);
        if self.pending >= self.threshold {
            self.flush_pending();
        }
    }

    #[inline]
    fn flush_pending(&mut self) {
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

    /// Commits all remaining pending bytes to `TaskNode` and marks the stream attempt finished.
    #[inline]
    pub fn flush(&mut self) {
        self.flush_pending();
        self.committed = true;
    }

    /// Alias for `flush()` explicitly marking successful completion of the stream transfer.
    #[inline]
    pub fn finish(&mut self) {
        self.flush();
    }

    /// Discards any unflushed bytes AND rolls back already-flushed bytes from `TaskNode`
    /// when a stream attempt fails mid-flight or its future is cancelled/dropped.
    #[inline]
    pub fn rollback(&mut self) {
        self.pending = 0;
        self.committed = true;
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
        if !self.committed {
            self.rollback();
        }
    }
}
