-- MorphCraft SQLite v3 Performance Indexes, Shader Canonicalization & Instant-Cache Schema

-- 1. Canonicalize historical shaderpack blobs (`"shader"` -> `"shaderpack"`)
UPDATE cas_blobs SET resource_type = 'shaderpack' WHERE resource_type = 'shader';

-- 2. Hot query covering indexes & unindexed foreign-key child columns
CREATE INDEX IF NOT EXISTS idx_install_jobs_state_updated
    ON install_jobs(state, updated_at);

CREATE INDEX IF NOT EXISTS idx_cas_blobs_icon_sha1
    ON cas_blobs(icon_sha1) WHERE icon_sha1 IS NOT NULL;

DROP INDEX IF EXISTS idx_instance_files_blob;
CREATE INDEX IF NOT EXISTS idx_instance_files_blob_link
    ON instance_files(blob_sha256, link_mode);

CREATE INDEX IF NOT EXISTS idx_accounts_ygg_root
    ON accounts(yggdrasil_api_root) WHERE yggdrasil_api_root IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_instances_bound_account
    ON instances(bound_account_id) WHERE bound_account_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_running_processes_instance
    ON running_processes(instance_id);

-- 3. Lightweight snapshot counts so listing snapshots avoids deserializing 100 KB `manifest_json` blobs
ALTER TABLE instance_snapshots ADD COLUMN mod_count INTEGER NOT NULL DEFAULT 0;
ALTER TABLE instance_snapshots ADD COLUMN resourcepack_count INTEGER NOT NULL DEFAULT 0;
ALTER TABLE instance_snapshots ADD COLUMN shaderpack_count INTEGER NOT NULL DEFAULT 0;
ALTER TABLE instance_snapshots ADD COLUMN total_tracked_files INTEGER NOT NULL DEFAULT -1;

-- 4. Incremental world-save `level.dat` NBT + icon + asynchronous size cache
CREATE TABLE IF NOT EXISTS instance_saves_cache (
    instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    folder_name TEXT NOT NULL,
    level_dat_mtime_ms INTEGER NOT NULL,
    level_dat_size INTEGER NOT NULL,
    world_name TEXT NOT NULL,
    game_mode TEXT,
    difficulty TEXT,
    hardcore INTEGER NOT NULL DEFAULT 0,
    mc_version_name TEXT,
    last_played_ms INTEGER,
    has_icon INTEGER NOT NULL DEFAULT 0,
    size_bytes INTEGER NOT NULL DEFAULT 0,
    size_computed_at_ms INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (instance_id, folder_name)
);
