use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use core_db::{Database, FsFileCacheRow, InstanceFileRow};
use core_types::{AppError, AppResult, ResolvedAppPaths, unix_timestamp_ms};
use tracing::{debug, warn};

use crate::cas::{blob_path_for_sha256, ingest_file_into_cas};
use crate::fs_fingerprint::{
    FileStatFingerprint, probe_instance_dirs_fingerprint, stat_file_fingerprint,
};
use crate::linker::{
    LinkMode, materialize_blob_to_instance, paths_refer_to_same_physical_file,
    rename_preserving_case_only_change, unlink_cas_entry, unseal_file_writable,
};
use crate::parsers::mod_metadata::{DetectedResourceKind, parse_archive_metadata};
use crate::parsers::sniffer::normalize_mod_filename;

use super::dir_probe::{
    CachedDirSyncState, MAX_CACHED_INSTANCE_DIR_FPS, StatHintMap, cache_row_matches_fp,
    make_dir_fp_key, misplaced_archive_reason, preserve_locked_entry_in_seen, scan_managed_dirs,
    synced_dir_fingerprints,
};
pub use super::dir_probe::{invalidate_synced_dir_fingerprint, peek_clean_synced_dir_report};
use super::{
    ContentDomain, InstanceSyncReport, default_resource_type_for_domain,
    disk_path_for_instance_file,
};

/// Synchronizes `<game_dir>/{mods,resourcepacks,shaderpacks}` with SQLite `instance_files`
/// and `fs_file_cache` using:
/// 1. Zero-`CreateFileW` directory quick-fingerprint (`< 0.3 ms` skip when untouched);
/// 2. `DirEntry::metadata()` `(disk_rel, size, mtime_ms)` fast-skip avoiding per-file `CreateFileW`;
/// 3. Single `has_cas_blobs_batch` verification + single `commit_instance_files_and_cache_batch` tx;
/// 4. Case-insensitive logical path dedup on Windows/macOS so `.jar` + `.jar.zip` never collide.
pub async fn sync_instance_content(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    is_running: bool,
) -> AppResult<InstanceSyncReport> {
    crate::snapshot::remember_app_paths(instance_id, paths);
    let (existing_files_vec, existing_cache_vec) = tokio::try_join!(
        db.list_instance_files(instance_id),
        db.list_fs_cache_for_instance(instance_id),
    )?;

    let existing_files: HashMap<String, InstanceFileRow> = existing_files_vec
        .into_iter()
        .map(|f| (f.relative_path.clone(), f))
        .collect();
    let existing_cache: HashMap<String, FsFileCacheRow> = existing_cache_vec
        .into_iter()
        .map(|c| (c.relative_path.clone(), c))
        .collect();

    let fp_key = make_dir_fp_key(instance_id, game_dir);
    let game_dir_for_fp = game_dir.to_path_buf();
    let cached_state_opt = synced_dir_fingerprints()
        .get(&fp_key)
        .map(|r| r.value().clone());
    if let Some(cached_state) = cached_state_opt
        && !is_running
        && existing_files.len() == cached_state.tracked_files_len
        && existing_cache.len() == cached_state.fs_cache_len
    {
        let gdir = game_dir_for_fp.clone();
        let live_fp = tokio::task::spawn_blocking(move || probe_instance_dirs_fingerprint(&gdir))
            .await
            .map_err(|e| AppError::Internal(format!("目录快速指纹探测异常: {e}")))?;
        if live_fp == cached_state.dir_fp {
            return Ok(cached_state.steady_report);
        }
    }

    let existing_files_lower: HashMap<String, &InstanceFileRow> = existing_files
        .values()
        .map(|f| (f.relative_path.to_ascii_lowercase(), f))
        .collect();

    // Build lightweight `(disk_rel -> (dev_id, ino, size, mtime_ms))` map so `scan_managed_dirs`
    // skips `CreateFileW` on unchanged cached entries!
    let known_stat_hints: StatHintMap = existing_cache
        .iter()
        .map(|(k, c)| {
            (
                k.clone(),
                FileStatFingerprint {
                    dev_id: c.dev_id.max(0) as u64,
                    ino: c.ino.max(0) as u64,
                    file_size: c.file_size.max(0) as u64,
                    mtime_ms: c.mtime_ms,
                },
            )
        })
        .collect();

    let game_dir_owned = game_dir.to_path_buf();
    let (dir_fp_before, scanned_entries) = tokio::task::spawn_blocking(move || {
        let fp = probe_instance_dirs_fingerprint(&game_dir_owned);
        let entries = scan_managed_dirs(&game_dir_owned, &known_stat_hints);
        (fp, entries)
    })
    .await
    .map_err(|e| AppError::Internal(format!("目录增量扫描线程异常: {e}")))?;

    // Batch-check all candidate `blob_sha256`s from `existing_cache` + `existing_files` in ONE query
    let candidate_shas: Vec<String> = {
        let mut set = HashSet::with_capacity(existing_cache.len() + existing_files.len());
        for c in existing_cache.values() {
            if let Some(sha) = c.blob_sha256.as_ref() {
                set.insert(sha.clone());
            }
        }
        for f in existing_files.values() {
            set.insert(f.blob_sha256.clone());
        }
        set.into_iter().collect()
    };
    let mut known_db_blobs = db.has_cas_blobs_batch(&candidate_shas).await?;

    let mut report = InstanceSyncReport {
        scanned_files: scanned_entries.len() as u32,
        ..Default::default()
    };

    let mut seen_logical: HashSet<String> = HashSet::with_capacity(scanned_entries.len());
    let mut seen_logical_lower: HashMap<String, String> =
        HashMap::with_capacity(scanned_entries.len());
    let mut seen_disk_rels: HashSet<String> = HashSet::with_capacity(scanned_entries.len());
    let mut file_upserts: Vec<InstanceFileRow> = Vec::new();
    let mut cache_upserts: Vec<FsFileCacheRow> = Vec::new();
    let mut mutated_disk = false;
    let mut saw_transient_io_lock = false;
    let now = unix_timestamp_ms() as i64;

    for entry in scanned_entries {
        seen_disk_rels.insert(entry.disk_rel.clone());

        // 1. Try fast stat cache by exact disk path first, then by `(dev_id, ino)` across renames/instances
        let matched_cache = existing_cache
            .get(&entry.disk_rel)
            .filter(|c| cache_row_matches_fp(c, entry.fp))
            .cloned();

        let matched_cache = match matched_cache {
            Some(c) => Some(c),
            None if entry.fp.has_valid_inode() => {
                let found = db
                    .find_fs_cache_by_dev_ino(entry.fp.dev_id as i64, entry.fp.ino as i64)
                    .await?
                    .filter(|c| {
                        cache_row_matches_fp(c, entry.fp)
                            && !(c.parse_error.is_some()
                                && ContentDomain::from_relative_path(&c.relative_path)
                                    != Some(entry.domain))
                    });
                if let Some(ref hit) = found
                    && let Some(ref sha) = hit.blob_sha256
                    && !known_db_blobs.contains(sha)
                    && db.get_cas_blob(sha).await?.is_some()
                {
                    known_db_blobs.insert(sha.clone());
                }
                found
            }
            None => None,
        };

        if let Some(cache_hit) = matched_cache {
            if cache_hit.blob_sha256.is_none() && cache_hit.parse_error.is_some() {
                report.skipped_errors += 1;
                continue;
            }
            if let Some(sha) = cache_hit.blob_sha256.as_deref() {
                let blob_path = blob_path_for_sha256(&paths.store_dir, sha);
                if known_db_blobs.contains(sha) && blob_path.is_file() {
                    report.cache_hits += 1;
                    let prev = existing_files.get(&entry.logical_rel).or_else(|| {
                        existing_files_lower
                            .get(&entry.logical_rel.to_ascii_lowercase())
                            .copied()
                    });

                    let link_mode = if let Some(p) = prev
                        && existing_cache.contains_key(&entry.disk_rel)
                        && p.blob_sha256 == sha
                    {
                        LinkMode::from_db_str(&p.link_mode)
                    } else {
                        let blob_fp = stat_file_fingerprint(&blob_path).ok();
                        if blob_fp.is_some_and(|bfp| bfp.same_physical_inode(entry.fp)) {
                            LinkMode::Hardlink
                        } else {
                            LinkMode::Copy
                        }
                    };

                    if link_mode == LinkMode::Hardlink {
                        report.hardlinked_count += 1;
                    } else {
                        report.copied_count += 1;
                    }

                    let need_db_update = prev.is_none_or(|p| {
                        p.relative_path != entry.logical_rel
                            || p.blob_sha256 != sha
                            || p.enabled != entry.enabled
                            || p.link_mode != link_mode.as_str()
                    });
                    if need_db_update {
                        report.updated_records += 1;
                        file_upserts.push(InstanceFileRow {
                            instance_id: instance_id.to_string(),
                            relative_path: entry.logical_rel.clone(),
                            blob_sha256: sha.to_string(),
                            link_mode: link_mode.as_str().to_string(),
                            enabled: entry.enabled,
                            origin: prev
                                .map(|p| p.origin.clone())
                                .unwrap_or_else(|| "local_sync".to_string()),
                            version_locked: prev.is_some_and(|p| p.version_locked),
                            updated_at: now,
                        });
                    }
                    if !existing_cache.contains_key(&entry.disk_rel) {
                        cache_upserts.push(FsFileCacheRow {
                            instance_id: instance_id.to_string(),
                            relative_path: entry.disk_rel.clone(),
                            dev_id: entry.fp.dev_id as i64,
                            ino: entry.fp.ino as i64,
                            file_size: entry.fp.file_size as i64,
                            mtime_ms: entry.fp.mtime_ms,
                            blob_sha256: Some(sha.to_string()),
                            detected_ext: cache_hit.detected_ext.clone(),
                            parse_error: None,
                            updated_at: now,
                        });
                    }
                    seen_logical_lower
                        .insert(entry.logical_rel.to_ascii_lowercase(), sha.to_string());
                    seen_logical.insert(entry.logical_rel);
                    continue;
                }
            }
        }

        // 1B. O(1) physical-inode fast-path via existing `instance_files` row
        if let Some(prev) = existing_files.get(&entry.logical_rel).or_else(|| {
            existing_files_lower
                .get(&entry.logical_rel.to_ascii_lowercase())
                .copied()
        }) {
            let blob_path = blob_path_for_sha256(&paths.store_dir, &prev.blob_sha256);
            if known_db_blobs.contains(&prev.blob_sha256)
                && blob_path.is_file()
                && stat_file_fingerprint(&blob_path)
                    .is_ok_and(|bfp| bfp.same_physical_inode(entry.fp))
            {
                report.cache_hits += 1;
                report.hardlinked_count += 1;
                if prev.enabled != entry.enabled
                    || !prev.link_mode.eq_ignore_ascii_case("hardlink")
                    || prev.relative_path != entry.logical_rel
                {
                    report.updated_records += 1;
                    file_upserts.push(InstanceFileRow {
                        instance_id: instance_id.to_string(),
                        relative_path: entry.logical_rel.clone(),
                        blob_sha256: prev.blob_sha256.clone(),
                        link_mode: LinkMode::Hardlink.as_str().to_string(),
                        enabled: entry.enabled,
                        origin: prev.origin.clone(),
                        version_locked: prev.version_locked,
                        updated_at: now,
                    });
                }
                cache_upserts.push(FsFileCacheRow {
                    instance_id: instance_id.to_string(),
                    relative_path: entry.disk_rel.clone(),
                    dev_id: entry.fp.dev_id as i64,
                    ino: entry.fp.ino as i64,
                    file_size: entry.fp.file_size as i64,
                    mtime_ms: entry.fp.mtime_ms,
                    blob_sha256: Some(prev.blob_sha256.clone()),
                    detected_ext: None,
                    parse_error: None,
                    updated_at: now,
                });
                seen_logical_lower.insert(
                    entry.logical_rel.to_ascii_lowercase(),
                    prev.blob_sha256.clone(),
                );
                seen_logical.insert(entry.logical_rel);
                continue;
            }
        }

        // 2. Cache miss: parse metadata + ingest into read-only CAS
        let disk_for_parse = entry.disk_path.clone();
        let name_for_parse = entry.base_name.clone();
        let domain = entry.domain;
        let parse_res = tokio::task::spawn_blocking(move || {
            parse_archive_metadata(&disk_for_parse, &name_for_parse)
        })
        .await
        .map_err(|e| AppError::Internal(format!("解析归档线程异常: {e}")))?;

        let (detected_kind, parsed_meta) = match parse_res {
            Ok((kind, mut meta)) => {
                if let Some(reason) = misplaced_archive_reason(domain, &kind) {
                    warn!(path = %entry.disk_rel, %reason, "Skipping misplaced archive in managed directory");
                    cache_upserts.push(FsFileCacheRow {
                        instance_id: instance_id.to_string(),
                        relative_path: entry.disk_rel.clone(),
                        dev_id: entry.fp.dev_id as i64,
                        ino: entry.fp.ino as i64,
                        file_size: entry.fp.file_size as i64,
                        mtime_ms: entry.fp.mtime_ms,
                        blob_sha256: None,
                        detected_ext: None,
                        parse_error: Some(reason),
                        updated_at: now,
                    });
                    report.skipped_errors += 1;
                    continue;
                }
                if meta.resource_type.is_empty() || meta.resource_type == "unknown" {
                    meta.resource_type = default_resource_type_for_domain(domain).to_string();
                }
                (kind, meta)
            }
            Err(err @ AppError::Io { .. }) => {
                saw_transient_io_lock = true;
                warn!(
                    path = %entry.disk_rel,
                    error = %err,
                    "Transient I/O or sharing lock while reading file; preserving existing DB state"
                );
                preserve_locked_entry_in_seen(
                    &entry.logical_rel,
                    &existing_files_lower,
                    &mut seen_logical,
                    &mut seen_logical_lower,
                );
                report.skipped_errors += 1;
                continue;
            }
            Err(err) => {
                warn!(path = %entry.disk_rel, error = %err, "Failed to parse external file; caching negative entry");
                cache_upserts.push(FsFileCacheRow {
                    instance_id: instance_id.to_string(),
                    relative_path: entry.disk_rel.clone(),
                    dev_id: entry.fp.dev_id as i64,
                    ino: entry.fp.ino as i64,
                    file_size: entry.fp.file_size as i64,
                    mtime_ms: entry.fp.mtime_ms,
                    blob_sha256: None,
                    detected_ext: None,
                    parse_error: Some(err.to_string()),
                    updated_at: now,
                });
                report.skipped_errors += 1;
                continue;
            }
        };

        let is_liteloader = parsed_meta.loader_flags.iter().any(|l| l == "liteloader");
        let blob_row = match ingest_file_into_cas(
            db,
            paths,
            &entry.disk_path,
            parsed_meta,
            "local_sync",
        )
        .await
        {
            Ok((row, _)) => row,
            Err(err @ AppError::Io { .. }) => {
                saw_transient_io_lock = true;
                warn!(
                    path = %entry.disk_rel,
                    error = %err,
                    "Transient I/O or sharing lock while hashing file; preserving existing DB state"
                );
                preserve_locked_entry_in_seen(
                    &entry.logical_rel,
                    &existing_files_lower,
                    &mut seen_logical,
                    &mut seen_logical_lower,
                );
                report.skipped_errors += 1;
                continue;
            }
            Err(err) => return Err(err),
        };
        known_db_blobs.insert(blob_row.sha256.clone());
        let blob_path = blob_path_for_sha256(&paths.store_dir, &blob_row.sha256);

        // Auto-normalize externally dropped malformed mod extensions (`.jar.zip`/`.apk`/`.JAR`) when idle,
        // checking case-insensitively on Windows/macOS so `sodium.jar` + `Sodium.jar.zip` never collide!
        let mut final_logical_rel = entry.logical_rel.clone();
        let mut final_disk_rel = entry.disk_rel.clone();
        let mut final_disk_path = entry.disk_path.clone();
        let mut old_malformed_path: Option<PathBuf> = None;

        if domain == ContentDomain::Mods
            && !is_running
            && detected_kind == DetectedResourceKind::Mod
        {
            let norm_name = normalize_mod_filename(&entry.base_name, is_liteloader);
            if norm_name != entry.base_name {
                let norm_logical = format!("mods/{norm_name}");
                let norm_lower = norm_logical.to_ascii_lowercase();
                if let Some(existing_sha) = seen_logical_lower.get(&norm_lower) {
                    if existing_sha == &blob_row.sha256 {
                        // Exact same content as already-tracked `mods/sodium.jar`: remove redundant `.jar.zip`
                        let dup_disk = entry.disk_path.clone();
                        let _ =
                            tokio::task::spawn_blocking(move || unlink_cas_entry(&dup_disk, None))
                                .await;
                        seen_disk_rels.remove(&entry.disk_rel);
                        mutated_disk = true;
                        continue;
                    }
                } else {
                    let norm_disk =
                        disk_path_for_instance_file(game_dir, &norm_logical, entry.enabled);
                    old_malformed_path = Some(entry.disk_path.clone());
                    seen_disk_rels.remove(&entry.disk_rel);
                    final_logical_rel = norm_logical.clone();
                    final_disk_rel = if entry.enabled {
                        norm_logical
                    } else {
                        format!("{norm_logical}.disabled")
                    };
                    final_disk_path = norm_disk;
                    seen_disk_rels.insert(final_disk_rel.clone());
                }
            }
        }

        let needs_deferred_normalization_on_idle = domain == ContentDomain::Mods
            && is_running
            && detected_kind == DetectedResourceKind::Mod
            && normalize_mod_filename(&entry.base_name, is_liteloader) != entry.base_name;

        let prev = existing_files
            .get(&final_logical_rel)
            .or_else(|| existing_files.get(&entry.logical_rel))
            .or_else(|| {
                existing_files_lower
                    .get(&final_logical_rel.to_ascii_lowercase())
                    .copied()
            })
            .or_else(|| {
                existing_files_lower
                    .get(&entry.logical_rel.to_ascii_lowercase())
                    .copied()
            });
        let explicitly_copied = prev.is_some_and(|p| p.link_mode.eq_ignore_ascii_case("copy"));

        let (link_mode, final_fp) = if is_running || explicitly_copied {
            let bfp = stat_file_fingerprint(&blob_path).ok();
            let mut mode = if bfp.is_some_and(|b| b.same_physical_inode(entry.fp)) {
                LinkMode::Hardlink
            } else {
                LinkMode::Copy
            };
            let mut fp = entry.fp;
            if explicitly_copied && !is_running {
                let old_c = old_malformed_path.clone();
                let disk_c = final_disk_path.clone();
                let blob_c = blob_path.clone();
                let needs_rename = old_c.as_ref().is_some_and(|o| o != &disk_c);
                if needs_rename || mode == LinkMode::Hardlink {
                    mutated_disk = true;
                    let (m, f) = tokio::task::spawn_blocking(move || -> AppResult<_> {
                        let res_mode = if needs_rename {
                            let src = old_c.as_deref().unwrap_or(&disk_c);
                            rename_preserving_case_only_change(src, &disk_c)?;
                            let _ = unseal_file_writable(&disk_c);
                            LinkMode::Copy
                        } else {
                            materialize_blob_to_instance(&blob_c, &disk_c, true)?
                        };
                        let fp = stat_file_fingerprint(&disk_c)?;
                        Ok((res_mode, fp))
                    })
                    .await
                    .map_err(|e| AppError::Internal(format!("维护独立副本线程异常: {e}")))??;
                    mode = m;
                    fp = f;
                }
            }
            (mode, fp)
        } else {
            mutated_disk = true;
            let blob_c = blob_path.clone();
            let disk_c = final_disk_path.clone();
            let old_c = old_malformed_path.clone();
            tokio::task::spawn_blocking(move || -> AppResult<_> {
                let is_case_only = old_c.as_ref().is_some_and(|old_p| {
                    old_p != &disk_c && paths_refer_to_same_physical_file(old_p, &disk_c)
                });
                if is_case_only && let Some(ref old_p) = old_c {
                    unlink_cas_entry(old_p, None)?;
                }
                let mode = materialize_blob_to_instance(&blob_c, &disk_c, false)?;
                if !is_case_only
                    && let Some(old_p) = old_c
                    && old_p != disk_c
                {
                    let _ = unlink_cas_entry(&old_p, None);
                }
                let fp = stat_file_fingerprint(&disk_c)?;
                Ok((mode, fp))
            })
            .await
            .map_err(|e| AppError::Internal(format!("去重物化线程异常: {e}")))??
        };

        if link_mode == LinkMode::Hardlink {
            report.hardlinked_count += 1;
        } else {
            report.copied_count += 1;
        }
        report.newly_ingested += 1;

        file_upserts.push(InstanceFileRow {
            instance_id: instance_id.to_string(),
            relative_path: final_logical_rel.clone(),
            blob_sha256: blob_row.sha256.clone(),
            link_mode: link_mode.as_str().to_string(),
            enabled: entry.enabled,
            origin: prev
                .map(|p| p.origin.clone())
                .unwrap_or_else(|| "local_sync".to_string()),
            version_locked: prev.is_some_and(|p| p.version_locked),
            updated_at: now,
        });

        let defer_cache_until_idle = is_running
            && (needs_deferred_normalization_on_idle
                || (!explicitly_copied && link_mode == LinkMode::Copy));
        if !defer_cache_until_idle {
            cache_upserts.push(FsFileCacheRow {
                instance_id: instance_id.to_string(),
                relative_path: final_disk_rel,
                dev_id: final_fp.dev_id as i64,
                ino: final_fp.ino as i64,
                file_size: final_fp.file_size as i64,
                mtime_ms: final_fp.mtime_ms,
                blob_sha256: Some(blob_row.sha256.clone()),
                detected_ext: None,
                parse_error: None,
                updated_at: now,
            });
        }

        seen_logical_lower.insert(
            final_logical_rel.to_ascii_lowercase(),
            blob_row.sha256.clone(),
        );
        seen_logical.insert(final_logical_rel);
    }

    // 3. Reconcile removed files from `instance_files` & stale `fs_file_cache` in ONE batch transaction!
    let mut deleted_file_paths = Vec::new();
    for old_rel in existing_files.keys() {
        let superseded_by_case = cfg!(any(target_os = "windows", target_os = "macos"))
            && seen_logical_lower.contains_key(&old_rel.to_ascii_lowercase());
        if !seen_logical.contains(old_rel) {
            if !superseded_by_case {
                report.removed_records += 1;
            }
            deleted_file_paths.push(old_rel.clone());
        }
    }

    let mut deleted_cache_paths = Vec::new();
    for old_disk_rel in existing_cache.keys() {
        if !seen_disk_rels.contains(old_disk_rel) {
            deleted_cache_paths.push(old_disk_rel.clone());
        }
    }

    let clear_peer_sync =
        !file_upserts.is_empty() || !deleted_file_paths.is_empty() || report.updated_records > 0;
    db.commit_instance_files_and_cache_batch(
        instance_id,
        &file_upserts,
        &cache_upserts,
        &deleted_file_paths,
        &deleted_cache_paths,
        clear_peer_sync,
    )
    .await?;

    if !is_running && !saw_transient_io_lock {
        let final_dir_fp = if mutated_disk {
            let gdir = game_dir.to_path_buf();
            tokio::task::spawn_blocking(move || probe_instance_dirs_fingerprint(&gdir))
                .await
                .unwrap_or(dir_fp_before)
        } else {
            dir_fp_before
        };

        let final_cache_keys: HashSet<&str> = existing_cache
            .keys()
            .map(String::as_str)
            .filter(|k| !deleted_cache_paths.iter().any(|d| d == k))
            .chain(cache_upserts.iter().map(|c| c.relative_path.as_str()))
            .collect();

        let map = synced_dir_fingerprints();
        if map.len() >= MAX_CACHED_INSTANCE_DIR_FPS {
            map.clear();
        }
        map.insert(
            fp_key,
            CachedDirSyncState {
                dir_fp: final_dir_fp,
                tracked_files_len: seen_logical.len(),
                fs_cache_len: final_cache_keys.len(),
                steady_report: InstanceSyncReport {
                    scanned_files: (report.cache_hits
                        + report.newly_ingested
                        + report.skipped_errors),
                    cache_hits: report.cache_hits + report.newly_ingested,
                    newly_ingested: 0,
                    removed_records: 0,
                    updated_records: 0,
                    skipped_errors: report.skipped_errors,
                    hardlinked_count: report.hardlinked_count,
                    copied_count: report.copied_count,
                },
            },
        );
    } else {
        invalidate_synced_dir_fingerprint(instance_id);
    }

    debug!(
        instance_id = %instance_id,
        scanned = report.scanned_files,
        cache_hits = report.cache_hits,
        newly_ingested = report.newly_ingested,
        removed = report.removed_records,
        updated = report.updated_records,
        "Synced instance content directory"
    );

    Ok(report)
}
