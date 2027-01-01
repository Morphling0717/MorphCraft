use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use core_db::{FsFileCacheRow, InstanceFileRow};
use dashmap::DashMap;
use tracing::warn;

use crate::fs_fingerprint::{
    FileStatFingerprint, probe_instance_dirs_fingerprint, stat_file_fingerprint, system_time_to_ms,
};
use crate::parsers::mod_metadata::DetectedResourceKind;
use crate::parsers::sniffer::strip_disabled_suffix;

use super::{ContentDomain, InstanceSyncReport, is_managed_filename};

pub(super) const MAX_CACHED_INSTANCE_DIR_FPS: usize = 128;

pub(super) type StatHintMap = HashMap<String, FileStatFingerprint>;

#[derive(Clone)]
pub(super) struct CachedDirSyncState {
    pub(super) dir_fp: [u64; 3],
    pub(super) tracked_files_len: usize,
    pub(super) fs_cache_len: usize,
    pub(super) steady_report: InstanceSyncReport,
}

pub(super) struct ScannedDiskEntry {
    pub(super) domain: ContentDomain,
    pub(super) disk_path: PathBuf,
    pub(super) disk_rel: String,
    pub(super) logical_rel: String,
    pub(super) base_name: String,
    pub(super) enabled: bool,
    pub(super) fp: FileStatFingerprint,
}

pub(super) fn synced_dir_fingerprints() -> &'static DashMap<String, CachedDirSyncState> {
    static MAP: OnceLock<DashMap<String, CachedDirSyncState>> = OnceLock::new();
    MAP.get_or_init(DashMap::new)
}

pub(super) fn make_dir_fp_key(instance_id: &str, game_dir: &Path) -> String {
    format!("{instance_id}|{}", game_dir.display())
}

/// Invalidates the in-memory `< 0.2 ms` directory quick-fingerprint for `instance_id`
/// whenever MorphCraft mutates files or cache rows for that instance.
pub fn invalidate_synced_dir_fingerprint(instance_id: &str) {
    let prefix = format!("{instance_id}|");
    synced_dir_fingerprints().retain(|k, _| !k.starts_with(&prefix));
}

/// Lock-free `< 0.2 ms` probe checking whether `game_dir/{mods,resourcepacks,shaderpacks}`
/// matches the last verified steady-state directory fingerprint in RAM.
/// Used by `src-tauri` to skip acquiring `instance_locks` when opening the Chest on an untouched folder!
pub fn peek_clean_synced_dir_report(
    instance_id: &str,
    game_dir: &Path,
) -> Option<InstanceSyncReport> {
    let key = make_dir_fp_key(instance_id, game_dir);
    let cached = synced_dir_fingerprints().get(&key)?.clone();
    let live_fp = probe_instance_dirs_fingerprint(game_dir);
    (live_fp == cached.dir_fp).then_some(cached.steady_report)
}

pub(super) fn preserve_locked_entry_in_seen(
    entry_logical_rel: &str,
    existing_files_lower: &HashMap<String, &InstanceFileRow>,
    seen_logical: &mut HashSet<String>,
    seen_logical_lower: &mut HashMap<String, String>,
) {
    seen_logical.insert(entry_logical_rel.to_string());
    if let Some(prev) = existing_files_lower.get(&entry_logical_rel.to_ascii_lowercase()) {
        seen_logical.insert(prev.relative_path.clone());
        seen_logical_lower.insert(
            prev.relative_path.to_ascii_lowercase(),
            prev.blob_sha256.clone(),
        );
    } else {
        seen_logical_lower.insert(entry_logical_rel.to_ascii_lowercase(), String::new());
    }
}

pub(super) fn misplaced_archive_reason(
    domain: ContentDomain,
    kind: &DetectedResourceKind,
) -> Option<String> {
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

pub(super) fn scan_managed_dirs(
    game_dir: &Path,
    known_stat_hints: &StatHintMap,
) -> Vec<ScannedDiskEntry> {
    let mut out = Vec::new();
    for domain in ContentDomain::all() {
        let dir = game_dir.join(domain.as_dir_name());
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };

        let mut raw_files: Vec<(String, PathBuf, bool, String, u64, i64)> = Vec::new();
        for entry in rd.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() || meta.file_type().is_symlink() {
                continue;
            }
            let disk_name = entry.file_name().to_string_lossy().to_string();
            if disk_name.starts_with('.') {
                continue;
            }
            let (base_slice, enabled) = strip_disabled_suffix(&disk_name);
            if !is_managed_filename(domain, base_slice) {
                continue;
            }
            let base_name = base_slice.to_string();
            let size = meta.len();
            let mtime_ms = meta.modified().map(system_time_to_ms).unwrap_or(0);
            raw_files.push((disk_name, entry.path(), enabled, base_name, size, mtime_ms));
        }

        // Visit enabled files before `.disabled` files so case-insensitive collisions prefer enabled
        raw_files.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));

        let mut seen_lower: HashSet<String> = HashSet::new();
        for (disk_name, path, enabled, base_name, size, mtime_ms) in raw_files {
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
            let disk_rel = format!("{}/{disk_name}", domain.as_dir_name());
            // Zero-CreateFileW fast path when `(disk_rel, size, mtime_ms)` matches `fs_file_cache`!
            let fp = if let Some(&cached_fp) = known_stat_hints.get(&disk_rel)
                && cached_fp.file_size == size
                && cached_fp.mtime_ms == mtime_ms
            {
                cached_fp
            } else {
                let Ok(fresh_fp) = stat_file_fingerprint(&path) else {
                    continue;
                };
                fresh_fp
            };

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

pub(super) fn cache_row_matches_fp(c: &FsFileCacheRow, fp: FileStatFingerprint) -> bool {
    if c.file_size != fp.file_size as i64 || c.mtime_ms != fp.mtime_ms {
        return false;
    }
    if fp.has_valid_inode() {
        c.dev_id == fp.dev_id as i64 && c.ino == fp.ino as i64
    } else {
        true
    }
}
