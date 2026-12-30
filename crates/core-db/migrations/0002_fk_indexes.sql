-- MorphCraft SQLite v2 Incremental Index Migration (Zero Table Schema Breakage)
-- Eliminates full-table scans on CAS GC (`ON DELETE CASCADE` on `cas_blob_uris`),
-- Time Machine snapshot listing/pruning, install job lookups, and deferred mutations.

CREATE INDEX IF NOT EXISTS idx_cas_blob_uris_blob
    ON cas_blob_uris(blob_sha256);

CREATE INDEX IF NOT EXISTS idx_instance_snapshots_inst_created
    ON instance_snapshots(instance_id, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_install_jobs_instance
    ON install_jobs(instance_id) WHERE instance_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_pending_mutations_instance
    ON pending_instance_mutations(instance_id, id ASC);
