-- MorphCraft SQLite v2 Baseline Schema (17 Tables)
-- Enforces PRAGMA foreign_keys = ON, WAL mode, and bidirectional native FK constraints.

-- 1. Global read-only CAS blob index
CREATE TABLE cas_blobs (
    sha256 TEXT PRIMARY KEY,
    sha1 TEXT NOT NULL,
    murmur2_fingerprint INTEGER,
    file_size INTEGER NOT NULL,
    resource_type TEXT NOT NULL,
    mod_id TEXT,
    mod_name TEXT,
    mod_version TEXT,
    loader_flags TEXT,
    provided_mod_ids_json TEXT,
    mixin_configs_json TEXT,
    max_class_major INTEGER,
    icon_sha1 TEXT,
    upstream_source TEXT,
    upstream_project_id TEXT,
    upstream_file_id TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX idx_cas_blobs_sha1 ON cas_blobs(sha1);
CREATE INDEX idx_cas_blobs_murmur2 ON cas_blobs(murmur2_fingerprint) WHERE murmur2_fingerprint IS NOT NULL;
CREATE INDEX idx_cas_blobs_mod_id ON cas_blobs(mod_id) WHERE mod_id IS NOT NULL;

-- 2. Yggdrasil external authentication servers (persisted raw metadata for offline prefetched launch)
CREATE TABLE yggdrasil_servers (
    api_root TEXT PRIMARY KEY,
    server_name TEXT NOT NULL,
    raw_metadata_json TEXT NOT NULL,
    non_email_login INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);

-- 3. Multi-account table (UUIDv7 PK decoupled from game profile UUID; RESTRICT protects accounts from server deletion)
CREATE TABLE accounts (
    id TEXT PRIMARY KEY,
    account_type TEXT NOT NULL,
    username TEXT NOT NULL,
    uuid TEXT NOT NULL,
    login_identifier TEXT,
    yggdrasil_api_root TEXT REFERENCES yggdrasil_servers(api_root) ON DELETE RESTRICT,
    skin_cache_path TEXT,
    offline_skin_json TEXT,
    is_default INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

-- 4. Game instances master table
CREATE TABLE instances (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    mc_version TEXT NOT NULL,
    primary_loader TEXT NOT NULL DEFAULT 'vanilla',
    primary_loader_version TEXT,
    install_stage TEXT NOT NULL DEFAULT 'ready',
    custom_game_dir TEXT,
    icon_path TEXT,
    bound_account_id TEXT REFERENCES accounts(id) ON DELETE SET NULL,
    java_override_path TEXT,
    jvm_memory_mode TEXT NOT NULL DEFAULT 'auto',
    jvm_max_mb INTEGER,
    jvm_gc_preset TEXT NOT NULL DEFAULT 'g1gc_tuned',
    extra_jvm_args TEXT,
    gpu_preference TEXT NOT NULL DEFAULT 'high_performance',
    ime_guard_policy TEXT NOT NULL DEFAULT 'auto',
    pre_load_hook TEXT,
    pre_launch_hook TEXT,
    wrapper_command TEXT,
    post_exit_hook TEXT,
    post_exit_policy TEXT NOT NULL DEFAULT 'always',
    modpack_meta_json TEXT,
    peer_sync_fingerprint TEXT,
    registered_shortcuts_json TEXT,
    last_exit_abnormal INTEGER NOT NULL DEFAULT 0,
    last_played_at INTEGER,
    total_playtime_sec INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

-- 5. Ordered component stack per instance (supports composite Forge + OptiFine + LiteLoader & LWJGL overrides)
CREATE TABLE instance_components (
    instance_id TEXT NOT NULL,
    component_uid TEXT NOT NULL,
    component_name TEXT NOT NULL,
    version TEXT NOT NULL,
    priority_order INTEGER NOT NULL,
    important INTEGER NOT NULL DEFAULT 0,
    dependency_only INTEGER NOT NULL DEFAULT 0,
    enabled INTEGER NOT NULL DEFAULT 1,
    custom_patch_json TEXT,
    PRIMARY KEY (instance_id, component_uid),
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
);

-- 6. Managed CAS-backed files per instance (native ON DELETE RESTRICT pins referenced CAS blobs)
CREATE TABLE instance_files (
    instance_id TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    blob_sha256 TEXT NOT NULL,
    link_mode TEXT NOT NULL DEFAULT 'hardlink',
    enabled INTEGER NOT NULL DEFAULT 1,
    origin TEXT NOT NULL,
    version_locked INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (instance_id, relative_path),
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE,
    FOREIGN KEY (blob_sha256) REFERENCES cas_blobs(sha256) ON DELETE RESTRICT
);
CREATE INDEX idx_instance_files_blob ON instance_files(blob_sha256);

-- 7. Modpack override baseline hashes (enables true 3-way lossless in-place merge for config/ & kubejs/)
CREATE TABLE instance_override_baselines (
    instance_id TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    pack_version_id TEXT NOT NULL,
    baseline_sha256 TEXT NOT NULL,
    file_size INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (instance_id, relative_path),
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
);

-- 8. Time-machine instance snapshots
CREATE TABLE instance_snapshots (
    id TEXT PRIMARY KEY,
    instance_id TEXT NOT NULL,
    trigger_reason TEXT NOT NULL,
    manifest_json TEXT NOT NULL,
    config_archive_path TEXT,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
);

-- 9. Persistent long-running jobs (crash recovery & rollback journal)
CREATE TABLE install_jobs (
    id TEXT PRIMARY KEY,
    instance_id TEXT REFERENCES instances(id) ON DELETE CASCADE,
    job_kind TEXT NOT NULL,
    state TEXT NOT NULL,
    rollback_snapshot_id TEXT,
    payload_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

-- 10. Native bidirectional FK pinning CAS blobs referenced by snapshots (0 triggers, 0 orphan locks)
CREATE TABLE snapshot_blob_refs (
    snapshot_id TEXT NOT NULL,
    blob_sha256 TEXT NOT NULL,
    PRIMARY KEY (snapshot_id, blob_sha256),
    FOREIGN KEY (snapshot_id) REFERENCES instance_snapshots(id) ON DELETE CASCADE,
    FOREIGN KEY (blob_sha256) REFERENCES cas_blobs(sha256) ON DELETE RESTRICT
);
CREATE INDEX idx_snapshot_blob_refs_blob ON snapshot_blob_refs(blob_sha256);

-- 11. Native bidirectional FK pinning CAS blobs referenced by active install jobs
CREATE TABLE install_job_blob_refs (
    job_id TEXT NOT NULL,
    blob_sha256 TEXT NOT NULL,
    PRIMARY KEY (job_id, blob_sha256),
    FOREIGN KEY (job_id) REFERENCES install_jobs(id) ON DELETE CASCADE,
    FOREIGN KEY (blob_sha256) REFERENCES cas_blobs(sha256) ON DELETE RESTRICT
);
CREATE INDEX idx_install_job_blob_refs_blob ON install_job_blob_refs(blob_sha256);

-- 12. Source URI -> CAS blob cache lookup (zero-bandwidth local hits)
CREATE TABLE cas_blob_uris (
    uri TEXT PRIMARY KEY,
    blob_sha256 TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (blob_sha256) REFERENCES cas_blobs(sha256) ON DELETE CASCADE
);

-- 13. Fast Inode stat cache & corrupted-archive negative cache (STRICTLY NO ctime; partial index skips ino=0)
CREATE TABLE fs_file_cache (
    instance_id TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    dev_id INTEGER NOT NULL,
    ino INTEGER NOT NULL,
    file_size INTEGER NOT NULL,
    mtime_ms INTEGER NOT NULL,
    blob_sha256 TEXT,
    detected_ext TEXT,
    parse_error TEXT,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (instance_id, relative_path),
    FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
);
CREATE INDEX idx_fs_file_cache_dev_ino ON fs_file_cache(dev_id, ino) WHERE ino != 0;

-- 14. Persisted running game processes across launcher restarts (PID reuse safe via os_start_time_sec)
CREATE TABLE running_processes (
    pid INTEGER NOT NULL,
    os_start_time_sec INTEGER NOT NULL,
    instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    started_at INTEGER NOT NULL,
    last_accounted_at INTEGER NOT NULL,
    latest_log_path TEXT,
    post_exit_hook TEXT,
    PRIMARY KEY (pid, os_start_time_sec)
);

-- 15. Deferred instance mutations queued while game process holds Windows file locks
CREATE TABLE pending_instance_mutations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    mutation_json TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

-- 16. Global business settings KV store
CREATE TABLE app_settings (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

-- 17. Local Java static probe cache (zero-subprocess cold startup scanning)
CREATE TABLE java_runtimes_cache (
    executable_path TEXT PRIMARY KEY,
    file_size INTEGER NOT NULL,
    mtime_ms INTEGER NOT NULL,
    java_version TEXT NOT NULL,
    major_version INTEGER NOT NULL,
    arch TEXT NOT NULL,
    vendor TEXT,
    is_managed INTEGER NOT NULL DEFAULT 0,
    verified_at INTEGER NOT NULL
);
