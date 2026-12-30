use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use core_db::{Database, FsFileCacheRow, InstanceFileRow};
use core_types::{AppError, AppResult, ResolvedAppPaths, unix_timestamp_ms};
use tracing::{debug, warn};

use crate::cas::{blob_path_for_sha256, ingest_file_into_cas};
use crate::fs_fingerprint::{FileStatFingerprint, stat_file_fingerprint};
use crate::linker::{
    LinkMode, materialize_blob_to_instance, paths_refer_to_same_physical_file,
    rename_preserving_case_only_change, unlink_cas_entry, unseal_file_writable,
};
use crate::parsers::mod_metadata::{DetectedResourceKind, parse_archive_metadata};
use crate::parsers::sniffer::{normalize_mod_filename, strip_disabled_suffix};

use super::{
    ContentDomain, InstanceSyncReport, default_resource_type_for_domain,
    disk_path_for_instance_file, is_managed_filename,
};

struct ScannedDiskEntry {
    domain: ContentDomain,
    disk_path: PathBuf,
    disk_rel: String,
    logical_rel: String,
    base_name: String,
    enabled: bool,
    fp: FileStatFingerprint,
}

/// Synchronizes `<game_dir>/{mods,resourcepacks,shaderpacks}` with SQLite `instance_files`
/// and `fs_file_cache` using the 64-bit `(dev_id, ino, file_size, mtime_ms)` fast-skip cache:
/// - Unchanged files skip hashing & parsing in 0ms;
/// - Corrupt archives hit negative cache (`parse_error`) without thrashing, whereas transient
///   OS sharing/lock errors (`AppError::Io`) never poison `fs_file_cache` or evict `instance_files`;
/// - Newly dropped external files are ingested into read-only CAS and deduplicated via hardlink
///   when `!is_running` (read-only metadata registration when `is_running`).
pub async fn sync_instance_content(
    db: &Database,
    paths: &ResolvedAppPaths,
    instance_id: &str,
    game_dir: &Path,
    is_running: bool,
) -> AppResult<InstanceSyncReport> {
    crate::snapshot::remember_app_paths(instance_id, paths);
    let existing_files_vec = db.list_instance_files(instance_id).await?;
    let existing_files: HashMap<String, InstanceFileRow> = existing_files_vec
        .into_iter()
        .map(|f| (f.relative_path.clone(), f))
        .collect();
    let existing_files_lower: HashMap<String, &InstanceFileRow> = existing_files
        .values()
        .map(|f| (f.relative_path.to_ascii_lowercase(), f))
        .collect();

    let existing_cache_vec = db.list_fs_cache_for_instance(instance_id).await?;
    let existing_cache: HashMap<String, FsFileCacheRow> = existing_cache_vec
        .into_iter()
        .map(|c| (c.relative_path.clone(), c))
        .collect();

    let game_dir_owned = game_dir.to_path_buf();
    let scanned_entries = tokio::task::spawn_blocking(move || scan_managed_dirs(&game_dir_owned))
        .await
        .map_err(|e| AppError::Internal(format!("目录增量扫描线程异常: {e}")))?;

    let mut report = InstanceSyncReport {
        scanned_files: scanned_entries.len() as u32,
        cache_hits: 0,
        newly_ingested: 0,
        removed_records: 0,
        skipped_errors: 0,
        hardlinked_count: 0,
        copied_count: 0,
    };

    let mut seen_logical: HashSet<String> = HashSet::with_capacity(scanned_entries.len());
    let mut seen_disk_rels: HashSet<String> = HashSet::with_capacity(scanned_entries.len());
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
            None if entry.fp.has_valid_inode() => db
                .find_fs_cache_by_dev_ino(entry.fp.dev_id as i64, entry.fp.ino as i64)
                .await?
                .filter(|c| {
                    cache_row_matches_fp(c, entry.fp)
                        && !(c.parse_error.is_some()
                            && ContentDomain::from_relative_path(&c.relative_path)
                                != Some(entry.domain))
                }),
            None => None,
        };

        if let Some(cache_hit) = matched_cache {
            if cache_hit.blob_sha256.is_none() && cache_hit.parse_error.is_some() {
                report.skipped_errors += 1;
                continue;
            }
            if let Some(sha) = cache_hit.blob_sha256.as_deref() {
                let blob_path = blob_path_for_sha256(&paths.store_dir, sha);
                if blob_path.is_file() && db.get_cas_blob(sha).await?.is_some() {
                    report.cache_hits += 1;
                    let blob_fp = stat_file_fingerprint(&blob_path).ok();
                    let link_mode = if blob_fp.is_some_and(|bfp| bfp.same_physical_inode(entry.fp))
                    {
                        LinkMode::Hardlink
                    } else {
                        LinkMode::Copy
                    };
                    if link_mode == LinkMode::Hardlink {
                        report.hardlinked_count += 1;
                    } else {
                        report.copied_count += 1;
                    }

                    // Fall back to case-insensitive match so case-only renames (`Sodium.jar` -> `sodium.jar`)
                    // hitting `(dev_id, ino)` preserve `origin` and `version_locked`.
                    let prev = existing_files.get(&entry.logical_rel).or_else(|| {
                        existing_files_lower
                            .get(&entry.logical_rel.to_ascii_lowercase())
                            .copied()
                    });
                    let need_db_update = prev.is_none_or(|p| {
                        p.relative_path != entry.logical_rel
                            || p.blob_sha256 != sha
                            || p.enabled != entry.enabled
                            || p.link_mode != link_mode.as_str()
                    });
                    if need_db_update {
                        db.upsert_instance_file(&InstanceFileRow {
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
                        })
                        .await?;
                    }
                    if !existing_cache.contains_key(&entry.disk_rel) {
                        let _ = db
                            .upsert_fs_cache_entry(&FsFileCacheRow {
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
                            })
                            .await;
                    }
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
            if blob_path.is_file()
                && stat_file_fingerprint(&blob_path)
                    .is_ok_and(|bfp| bfp.same_physical_inode(entry.fp))
                && db.get_cas_blob(&prev.blob_sha256).await?.is_some()
            {
                report.cache_hits += 1;
                report.hardlinked_count += 1;
                if prev.enabled != entry.enabled
                    || !prev.link_mode.eq_ignore_ascii_case("hardlink")
                    || prev.relative_path != entry.logical_rel
                {
                    db.upsert_instance_file(&InstanceFileRow {
                        instance_id: instance_id.to_string(),
                        relative_path: entry.logical_rel.clone(),
                        blob_sha256: prev.blob_sha256.clone(),
                        link_mode: LinkMode::Hardlink.as_str().to_string(),
                        enabled: entry.enabled,
                        origin: prev.origin.clone(),
                        version_locked: prev.version_locked,
                        updated_at: now,
                    })
                    .await?;
                }
                let _ = db
                    .upsert_fs_cache_entry(&FsFileCacheRow {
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
                    })
                    .await;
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
                    let _ = db
                        .upsert_fs_cache_entry(&FsFileCacheRow {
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
                        })
                        .await;
                    report.skipped_errors += 1;
                    continue;
                }
                if meta.resource_type.is_empty() || meta.resource_type == "unknown" {
                    meta.resource_type = default_resource_type_for_domain(domain).to_string();
                }
                (kind, meta)
            }
            Err(err @ AppError::Io { .. }) => {
                // Transient file lock (`ERROR_SHARING_VIOLATION` / `PermissionDenied`):
                // NEVER write a negative `parse_error` row into `fs_file_cache` and preserve
                // existing `instance_files` records until the file handle is released.
                warn!(
                    path = %entry.disk_rel,
                    error = %err,
                    "Transient I/O or sharing lock while reading file; preserving existing DB state"
                );
                preserve_locked_entry_in_seen(
                    &entry.logical_rel,
                    &existing_files_lower,
                    &mut seen_logical,
                );
                report.skipped_errors += 1;
                continue;
            }
            Err(err) => {
                // Corrupt archive: write negative cache so subsequent syncs skip in 0ms
                warn!(path = %entry.disk_rel, error = %err, "Failed to parse external file; caching negative entry");
                let _ = db
                    .upsert_fs_cache_entry(&FsFileCacheRow {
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
                    })
                    .await;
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
                warn!(
                    path = %entry.disk_rel,
                    error = %err,
                    "Transient I/O or sharing lock while hashing file; preserving existing DB state"
                );
                preserve_locked_entry_in_seen(
                    &entry.logical_rel,
                    &existing_files_lower,
                    &mut seen_logical,
                );
                report.skipped_errors += 1;
                continue;
            }
            Err(err) => return Err(err),
        };
        let blob_path = blob_path_for_sha256(&paths.store_dir, &blob_row.sha256);

        // Auto-normalize externally dropped malformed mod extensions (`.jar.zip`/`.apk`/`.JAR`) when idle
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
                let norm_disk = disk_path_for_instance_file(game_dir, &norm_logical, entry.enabled);
                if !seen_logical.contains(&norm_logical) {
                    old_malformed_path = Some(entry.disk_path.clone());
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

        db.upsert_instance_file(&InstanceFileRow {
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
        })
        .await?;

        let defer_cache_until_idle = is_running
            && (needs_deferred_normalization_on_idle
                || (!explicitly_copied && link_mode == LinkMode::Copy));
        if !defer_cache_until_idle {
            db.upsert_fs_cache_entry(&FsFileCacheRow {
                instance_id: instance_id.to_string(),
                relative_path: final_disk_rel,
                dev_id: final_fp.dev_id as i64,
                ino: final_fp.ino as i64,
                file_size: final_fp.file_size as i64,
                mtime_ms: final_fp.mtime_ms,
                blob_sha256: Some(blob_row.sha256),
                detected_ext: None,
                parse_error: None,
                updated_at: now,
            })
            .await?;
        }

        seen_logical.insert(final_logical_rel);
    }

    // 3. Reconcile removed files from `instance_files`
    for old_rel in existing_files.keys() {
        if !seen_logical.contains(old_rel) {
            db.delete_instance_file(instance_id, old_rel).await?;
            report.removed_records += 1;
        }
    }

    // 4. Prune stale `fs_file_cache` entries
    for old_disk_rel in existing_cache.keys() {
        if !seen_disk_rels.contains(old_disk_rel) {
            let _ = db.delete_fs_cache_entry(instance_id, old_disk_rel).await;
        }
    }

    debug!(
        instance_id = %instance_id,
        scanned = report.scanned_files,
        cache_hits = report.cache_hits,
        newly_ingested = report.newly_ingested,
        removed = report.removed_records,
        "Synced instance content directory"
    );

    Ok(report)
}

fn preserve_locked_entry_in_seen(
    entry_logical_rel: &str,
    existing_files_lower: &HashMap<String, &InstanceFileRow>,
    seen_logical: &mut HashSet<String>,
) {
    seen_logical.insert(entry_logical_rel.to_string());
    if let Some(prev) = existing_files_lower.get(&entry_logical_rel.to_ascii_lowercase()) {
        seen_logical.insert(prev.relative_path.clone());
    }
}

fn misplaced_archive_reason(domain: ContentDomain, kind: &DetectedResourceKind) -> Option<String> {
    match (domain, kind) {
        (_, DetectedResourceKind::Modpack { format_label, .. }) => Some(format!(
            "检测到整合包 ({format_label}) 被放入 {} 目录，已跳过",
            domain.as_dir_name()
        )),
        (_, DetectedResourceKind::WorldSave { .. }) => Some(format!(
            "检测到地图存档被误放入 {} 目录，请拖入主界面自动解压至 saves/",
            domain.as_dir_name()
        )),
        (ContentDomain::Mods, DetectedResourceKind::OptiFineInstaller { .. }) => {
            Some("检测到 OptiFine 安装包被直接放入 mods/，请通过「版本组件」安装".to_string())
        }
        (ContentDomain::Mods, DetectedResourceKind::ResourcePack { .. }) => {
            Some("检测到材质包被误放入 mods/ 目录，请移至 resourcepacks/".to_string())
        }
        (ContentDomain::Mods, DetectedResourceKind::ShaderPack { .. }) => {
            Some("检测到光影包被误放入 mods/ 目录，请移至 shaderpacks/".to_string())
        }
        (ContentDomain::Mods, DetectedResourceKind::DataPack) => {
            Some("检测到数据包被误放入 mods/ 目录，请放入具体存档的 datapacks/".to_string())
        }
        _ => None,
    }
}

fn scan_managed_dirs(game_dir: &Path) -> Vec<ScannedDiskEntry> {
    let mut out = Vec::new();
    for domain in ContentDomain::all() {
        let dir = game_dir.join(domain.as_dir_name());
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };

        let mut raw_files: Vec<(String, PathBuf, bool, String)> = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.file_type().is_symlink() {
                continue;
            }
            let disk_name = entry.file_name().to_string_lossy().to_string();
            if disk_name.starts_with('.') {
                continue;
            }
            let (base_name, enabled) = strip_disabled_suffix(&disk_name);
            if !is_managed_filename(domain, base_name) {
                continue;
            }
            let base_owned = base_name.to_string();
            raw_files.push((disk_name, path, enabled, base_owned));
        }

        // Visit enabled files before `.disabled` files so case-insensitive collisions prefer enabled
        raw_files.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));

        let mut seen_lower: HashSet<String> = HashSet::new();
        for (disk_name, path, enabled, base_name) in raw_files {
            let logical_rel = format!("{}/{base_name}", domain.as_dir_name());
            let lower_key = logical_rel.to_ascii_lowercase();
            if !seen_lower.insert(lower_key) {
                warn!(
                    file = %disk_name,
                    domain = domain.as_dir_name(),
                    "Skipping case-insensitive duplicate content file during sync"
                );
                continue;
            }
            let Ok(fp) = stat_file_fingerprint(&path) else {
                continue;
            };
            let disk_rel = format!("{}/{disk_name}", domain.as_dir_name());
            out.push(ScannedDiskEntry {
                domain,
                disk_path: path,
                disk_rel,
                logical_rel,
                base_name,
                enabled,
                fp,
            });
        }
    }
    out
}

fn cache_row_matches_fp(c: &FsFileCacheRow, fp: FileStatFingerprint) -> bool {
    if c.file_size != fp.file_size as i64 || c.mtime_ms != fp.mtime_ms {
        return false;
    }
    if fp.has_valid_inode() {
        c.dev_id == fp.dev_id as i64 && c.ino == fp.ino as i64
    } else {
        true
    }
}
