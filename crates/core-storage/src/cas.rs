use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use core_db::{CasBlobRow, Database, InstallJobRow};
use core_types::{AppError, AppResult, ResolvedAppPaths, SafeJsUint, unix_timestamp_ms};
use serde::{Deserialize, Serialize};
use sha1::{Digest as _, Sha1};
use specta::Type;
use tokio::sync::RwLock as AsyncRwLock;
use tracing::{debug, info, warn};
use uuid::Uuid;

/// Process-wide concurrency gate between concurrent CAS ingestions (`read` shared lock) and
/// `gc_cas_blobs` (`write` exclusive lock), guaranteeing GC can never physically delete a blob
/// while another task is re-ingesting or pinning it into SQLite.
fn cas_gc_gate() -> &'static AsyncRwLock<()> {
    static GATE: OnceLock<AsyncRwLock<()>> = OnceLock::new();
    GATE.get_or_init(|| AsyncRwLock::new(()))
}

/// Acquires the shared CAS GC read lock so callers performing multi-step physical blob checks
/// or fast-path SQLite pinning cannot race against `gc_cas_blobs`.
pub async fn hold_cas_gc_read_guard() -> tokio::sync::RwLockReadGuard<'static, ()> {
    cas_gc_gate().read().await
}

/// Scoped `install_jobs` pin guard that registers a transient `"running"` install job so blobs
/// ingested with `Some(pin.job_id())` are pinned in `install_job_blob_refs` (`ON DELETE RESTRICT`)
/// and protected against concurrent `gc_cas_blobs(0)` until `finish` is called.
#[derive(Debug)]
pub struct ScopedInstallJobPin {
    job_id: String,
}

impl ScopedInstallJobPin {
    pub async fn acquire(
        db: &Database,
        instance_id: Option<&str>,
        job_type: &str,
    ) -> AppResult<Self> {
        let job_id = Uuid::now_v7().to_string();
        let now = unix_timestamp_ms() as i64;
        db.create_install_job(&InstallJobRow {
            id: job_id.clone(),
            instance_id: instance_id.map(ToString::to_string),
            job_kind: job_type.to_string(),
            state: "running".to_string(),
            rollback_snapshot_id: None,
            payload_json: "{}".to_string(),
            updated_at: now,
        })
        .await?;
        Ok(Self { job_id })
    }

    pub fn job_id(&self) -> &str {
        &self.job_id
    }

    pub async fn finish(self, db: &Database, succeeded: bool) {
        let now = unix_timestamp_ms() as i64;
        let res = if succeeded {
            db.complete_install_job(&self.job_id, now).await
        } else {
            db.fail_install_job(&self.job_id, "failed", "{}", now).await
        };
        if let Err(err) = res {
            warn!(
                job_id = %self.job_id,
                error = %err,
                "Failed to finalize ScopedInstallJobPin"
            );
        }
    }
}

use crate::linker::{
    atomic_rename_with_backoff, mark_staging_dir_hidden, seal_file_readonly, unseal_file_writable,
};
use crate::murmur2::{StreamedFileHashes, copy_and_hash_file_streaming};

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_ICON_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct ParsedBlobMetadata {
    pub resource_type: String,
    pub mod_id: Option<String>,
    pub mod_name: Option<String>,
    pub mod_version: Option<String>,
    pub loader_flags: Vec<String>,
    pub provided_mod_ids: Vec<String>,
    pub mixin_configs: Vec<String>,
    pub max_class_major: Option<u32>,
    pub icon_png_bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CasGcReport {
    pub inspected_candidates: u32,
    pub deleted_blobs: u32,
    pub freed_bytes: SafeJsUint,
    pub skipped_pinned: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CasStorageStatsDto {
    pub unique_blobs: u32,
    pub physical_bytes: SafeJsUint,
    pub instance_links_count: u32,
    pub logical_instance_bytes: SafeJsUint,
    pub hardlinked_files_count: u32,
    pub copied_files_count: u32,
    pub saved_bytes: SafeJsUint,
    pub unreferenced_blobs_count: u32,
    pub unreferenced_bytes: SafeJsUint,
}

/// Returns `store/blobs/<sha256[0..2]>/<full_sha256>`.
pub fn blob_path_for_sha256(store_dir: &Path, sha256: &str) -> PathBuf {
    let prefix = sha256.get(0..2).unwrap_or("00");
    store_dir.join("blobs").join(prefix).join(sha256)
}

/// Returns `store/icons/<icon_sha1>.png`.
pub fn icon_path_for_sha1(store_dir: &Path, icon_sha1: &str) -> PathBuf {
    store_dir.join("icons").join(format!("{icon_sha1}.png"))
}

/// Loads a cached PNG icon as a CSP-safe `data:image/png;base64,...` URI.
/// Strictly validates `icon_sha1` as 40 ASCII hex characters to prevent path traversal.
pub fn load_icon_data_uri(store_dir: &Path, icon_sha1: Option<&str>) -> Option<String> {
    let sha1 = icon_sha1?.trim();
    if sha1.len() != 40 || !sha1.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let path = icon_path_for_sha1(store_dir, sha1);
    let bytes = fs::read(&path).ok()?;
    if bytes.len() > MAX_ICON_BYTES || !bytes.starts_with(PNG_MAGIC) {
        return None;
    }
    Some(format!(
        "data:image/png;base64,{}",
        BASE64_STD.encode(&bytes)
    ))
}

/// Saves PNG icon bytes into `store/icons/<sha1>.png` after verifying the PNG magic header and size cap.
pub fn store_icon_png(store_dir: &Path, png_bytes: &[u8]) -> Option<String> {
    if png_bytes.is_empty() || png_bytes.len() > MAX_ICON_BYTES || !png_bytes.starts_with(PNG_MAGIC)
    {
        return None;
    }
    let icon_sha1 = hex::encode(Sha1::digest(png_bytes));
    let dst = icon_path_for_sha1(store_dir, &icon_sha1);
    if dst.is_file() {
        return Some(icon_sha1);
    }
    let parent = dst.parent()?;
    if fs::create_dir_all(parent).is_err() {
        return None;
    }
    let tmp = parent.join(format!(".icon_{}.tmp", Uuid::now_v7().simple()));
    if let Ok(mut f) = File::create(&tmp)
        && f.write_all(png_bytes).is_ok()
        && f.sync_data().is_ok()
    {
        drop(f);
        if atomic_rename_with_backoff(&tmp, &dst).is_ok() {
            return Some(icon_sha1);
        }
    }
    let _ = fs::remove_file(&tmp);
    None
}

/// Ingests any local file into the global read-only CAS pool (`store/blobs/<xx>/<sha256>`),
/// seals it `readonly = true`, persists optional PNG icon, and upserts `cas_blobs` in SQLite.
pub async fn ingest_file_into_cas(
    db: &Database,
    paths: &ResolvedAppPaths,
    src_path: &Path,
    parsed: ParsedBlobMetadata,
    upstream_source: &str,
) -> AppResult<(CasBlobRow, StreamedFileHashes)> {
    ingest_file_into_cas_with_provenance(db, paths, src_path, parsed, upstream_source, None, None)
        .await
}

/// Ingests a local file into the global read-only CAS pool while recording exact upstream
/// platform provenance (`upstream_source`, `upstream_project_id`, `upstream_file_id`).
pub async fn ingest_file_into_cas_with_provenance(
    db: &Database,
    paths: &ResolvedAppPaths,
    src_path: &Path,
    parsed: ParsedBlobMetadata,
    upstream_source: &str,
    upstream_project_id: Option<&str>,
    upstream_file_id: Option<&str>,
) -> AppResult<(CasBlobRow, StreamedFileHashes)> {
    ingest_file_into_cas_with_provenance_and_pin(
        db,
        paths,
        src_path,
        parsed,
        upstream_source,
        upstream_project_id,
        upstream_file_id,
        None,
    )
    .await
}

/// Same as `ingest_file_into_cas_with_provenance`, additionally pinning `pin_job_id` inside
/// the exact same SQLite `BEGIN IMMEDIATE` transaction so concurrent aggressive GC cannot race.
#[allow(clippy::too_many_arguments)]
pub async fn ingest_file_into_cas_with_provenance_and_pin(
    db: &Database,
    paths: &ResolvedAppPaths,
    src_path: &Path,
    parsed: ParsedBlobMetadata,
    upstream_source: &str,
    upstream_project_id: Option<&str>,
    upstream_file_id: Option<&str>,
    pin_job_id: Option<&str>,
) -> AppResult<(CasBlobRow, StreamedFileHashes)> {
    // Hold shared CAS GC read lock across physical materialization AND SQLite upsert+pin so
    // `gc_cas_blobs` cannot delete `blob_dst` mid-ingestion.
    let _gc_read_guard = cas_gc_gate().read().await;
    let src_owned = src_path.to_path_buf();
    let store_dir = paths.store_dir.clone();

    let (hashes, icon_sha1) = tokio::task::spawn_blocking(move || -> AppResult<_> {
        let tmp_dir = store_dir.join(".tmp");
        fs::create_dir_all(&tmp_dir).map_err(|e| AppError::io("创建 CAS 暂存目录", e))?;
        mark_staging_dir_hidden(&tmp_dir);

        let tmp_blob = tmp_dir.join(format!("{}.blob.tmp", Uuid::now_v7().simple()));
        struct TmpBlobGuard(Option<PathBuf>);
        impl Drop for TmpBlobGuard {
            fn drop(&mut self) {
                if let Some(p) = self.0.take() {
                    let _ = fs::remove_file(p);
                }
            }
        }
        let mut tmp_guard = TmpBlobGuard(Some(tmp_blob.clone()));

        // Single-open streaming copy + hash eliminates any TOCTOU if the source file mutates mid-import
        let hashes = copy_and_hash_file_streaming(&src_owned, &tmp_blob)?;
        let blob_dst = blob_path_for_sha256(&store_dir, &hashes.sha256);

        if blob_dst.is_file() && fs::metadata(&blob_dst).is_ok_and(|m| m.len() == hashes.file_size)
        {
            // Blob already intact in CAS; discard temp copy and ensure read-only seal
            let _ = seal_file_readonly(&blob_dst);
        } else {
            if let Some(parent) = blob_dst.parent() {
                fs::create_dir_all(parent).map_err(|e| AppError::io("创建 CAS 分片目录", e))?;
            }
            // Repair truncated/corrupt existing read-only blob cleanly before atomic rename
            if blob_dst.is_file() {
                let _ = unseal_file_writable(&blob_dst);
                let _ = fs::remove_file(&blob_dst);
            }
            if let Err(err) = atomic_rename_with_backoff(&tmp_blob, &blob_dst) {
                // Race with concurrent ingestion of the exact same sha256
                if !(blob_dst.is_file()
                    && fs::metadata(&blob_dst).is_ok_and(|m| m.len() == hashes.file_size))
                {
                    return Err(err);
                }
            } else {
                tmp_guard.0 = None;
            }
            seal_file_readonly(&blob_dst)?;
        }

        let icon_sha1 = parsed
            .icon_png_bytes
            .as_deref()
            .and_then(|bytes| store_icon_png(&store_dir, bytes));

        Ok((hashes, icon_sha1))
    })
    .await
    .map_err(|e| AppError::Internal(format!("CAS 入池任务线程异常: {e}")))??;

    let resource_type = if parsed.resource_type.is_empty() {
        "unknown".to_string()
    } else {
        parsed.resource_type
    };

    let loader_flags = (!parsed.loader_flags.is_empty())
        .then(|| serde_json::to_string(&parsed.loader_flags).ok())
        .flatten();
    let provided_mod_ids_json = (!parsed.provided_mod_ids.is_empty())
        .then(|| serde_json::to_string(&parsed.provided_mod_ids).ok())
        .flatten();
    let mixin_configs_json = (!parsed.mixin_configs.is_empty())
        .then(|| serde_json::to_string(&parsed.mixin_configs).ok())
        .flatten();

    let clean_source = upstream_source.trim();
    let stored_upstream_source = if clean_source.is_empty() {
        None
    } else {
        Some(clean_source.to_string())
    };

    let row = CasBlobRow {
        sha256: hashes.sha256.clone(),
        sha1: hashes.sha1.clone(),
        murmur2_fingerprint: Some(i64::from(hashes.murmur2)),
        file_size: hashes.file_size as i64,
        resource_type,
        mod_id: parsed.mod_id,
        mod_name: parsed.mod_name,
        mod_version: parsed.mod_version,
        loader_flags,
        provided_mod_ids_json,
        mixin_configs_json,
        max_class_major: parsed.max_class_major.map(i64::from),
        icon_sha1,
        upstream_source: stored_upstream_source,
        upstream_project_id: upstream_project_id.map(ToString::to_string),
        upstream_file_id: upstream_file_id.map(ToString::to_string),
        created_at: unix_timestamp_ms() as i64,
    };

    db.upsert_cas_blob_and_pin_job(&row, pin_job_id).await?;
    debug!(
        sha256 = %row.sha256,
        resource_type = %row.resource_type,
        mod_id = ?row.mod_id,
        "Ingested file into read-only CAS store"
    );
    Ok((row, hashes))
}

/// Queries live CAS deduplication & space-saving statistics.
pub async fn get_cas_storage_stats(db: &Database) -> AppResult<CasStorageStatsDto> {
    let row = db.get_cas_storage_stats().await?;
    Ok(CasStorageStatsDto {
        unique_blobs: row.unique_blobs.max(0) as u32,
        physical_bytes: SafeJsUint::new_saturating(row.physical_bytes.max(0) as u64),
        instance_links_count: row.instance_links_count.max(0) as u32,
        logical_instance_bytes: SafeJsUint::new_saturating(row.logical_instance_bytes.max(0) as u64),
        hardlinked_files_count: row.hardlinked_files_count.max(0) as u32,
        copied_files_count: row.copied_files_count.max(0) as u32,
        saved_bytes: SafeJsUint::new_saturating(row.saved_bytes.max(0) as u64),
        unreferenced_blobs_count: row.unreferenced_blobs_count.max(0) as u32,
        unreferenced_bytes: SafeJsUint::new_saturating(row.unreferenced_bytes.max(0) as u64),
    })
}

/// Race-free CAS Garbage Collector:
/// Deletes ONLY blobs unreferenced by `instance_files`, `snapshot_blob_refs`, and
/// `install_job_blob_refs` (strictly enforced by SQLite `ON DELETE RESTRICT`), and older than
/// `min_age_ms`. Deletes the DB row under `BEGIN IMMEDIATE` FIRST, and removes the physical
/// read-only file ONLY if SQLite confirmed zero active references!
pub async fn gc_cas_blobs(
    db: &Database,
    paths: &ResolvedAppPaths,
    min_age_ms: u64,
) -> AppResult<CasGcReport> {
    // Exclusive write lock ensures zero in-flight CAS ingestions can race with physical deletion.
    let _gc_write_guard = cas_gc_gate().write().await;
    let now_ms = unix_timestamp_ms();
    let cutoff = now_ms.saturating_sub(min_age_ms) as i64;
    let candidates = db.list_unreferenced_blobs(cutoff).await?;
    let pending_jsons = db
        .list_all_pending_mutation_jsons()
        .await
        .unwrap_or_default();
    let inspected_candidates = candidates.len() as u32;

    let mut deleted_blobs = 0u32;
    let mut freed_bytes = 0u64;
    let mut skipped_pinned = 0u32;

    for (sha256, file_size) in candidates {
        // Never reclaim a blob still queued in a running instance's deferred mutation queue
        if pending_jsons.iter().any(|j| j.contains(&sha256)) {
            skipped_pinned += 1;
            continue;
        }
        match db.delete_cas_blob_if_unreferenced(&sha256).await? {
            true => {
                let blob_file = blob_path_for_sha256(&paths.store_dir, &sha256);
                let removed_ok = tokio::task::spawn_blocking(move || {
                    if !blob_file.is_file() {
                        return true;
                    }
                    let _ = unseal_file_writable(&blob_file);
                    fs::remove_file(&blob_file).is_ok()
                })
                .await
                .unwrap_or(false);

                if !removed_ok {
                    warn!(sha256 = %sha256, "Deleted cas_blobs row but failed to remove physical blob file");
                }
                deleted_blobs += 1;
                freed_bytes = freed_bytes.saturating_add(file_size.max(0) as u64);
            }
            false => {
                skipped_pinned += 1;
            }
        }
    }

    if deleted_blobs > 0 {
        info!(
            deleted_blobs,
            freed_bytes, "CAS garbage collection completed"
        );
    }

    // Best-effort sweep of unreferenced `store/icons/*.png` older than `min_age_ms`
    if let Ok(referenced_icons) = db.list_referenced_icon_sha1s().await {
        let icons_dir = paths.store_dir.join("icons");
        let _ = tokio::task::spawn_blocking(move || {
            let Ok(rd) = fs::read_dir(&icons_dir) else {
                return;
            };
            let referenced: std::collections::HashSet<String> =
                referenced_icons.into_iter().collect();
            let now_sys = std::time::SystemTime::now();
            let min_age = std::time::Duration::from_millis(min_age_ms);
            for entry in rd.flatten() {
                let path = entry.path();
                let Some(stem) = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_suffix(".png"))
                else {
                    continue;
                };
                if referenced.contains(stem) {
                    continue;
                }
                let old_enough = min_age.is_zero()
                    || fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| now_sys.duration_since(t).ok())
                        .is_some_and(|age| age >= min_age);
                if old_enough {
                    let _ = fs::remove_file(&path);
                }
            }
        })
        .await;
    }

    Ok(CasGcReport {
        inspected_candidates,
        deleted_blobs,
        freed_bytes: SafeJsUint::new_saturating(freed_bytes),
        skipped_pinned,
    })
}
