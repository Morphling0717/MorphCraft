use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Component, Path, PathBuf};

use core_types::{AppError, AppResult, SafeJsUint};
use serde::{Deserialize, Serialize};
use specta::Type;
use uuid::Uuid;
use zip::ZipArchive;

use crate::fs_fingerprint::system_time_to_ms;
use crate::linker::{atomic_rename_with_backoff, mark_staging_dir_hidden, unseal_file_writable};
use crate::parsers::lenient_zip::decode_zip_name_bytes;
use crate::world_nbt::parse_level_dat_summary;
pub use crate::world_nbt::{compute_and_persist_world_save_sizes, list_instance_saves_cached};

/// Hard upper bound for a single extracted world archive (16 GiB) to block Zip-Bomb attacks.
const MAX_WORLD_EXTRACT_BYTES: u64 = 16 * 1024 * 1024 * 1024;

const WINDOWS_RESERVED_DEVICE_NAMES: &[&str] = &[
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "COM0",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM\u{00B9}",
    "COM\u{00B2}",
    "COM\u{00B3}",
    "LPT0",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT\u{00B9}",
    "LPT\u{00B2}",
    "LPT\u{00B3}",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorldArchivePeelPlan {
    pub internal_world_root_prefix: String,
    pub suggested_world_folder_name: String,
    pub companion_resourcepack_entries: Vec<String>,
    pub readme_entries: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorldSaveSummaryDto {
    pub folder_name: String,
    pub display_name: String,
    pub path: String,
    pub has_level_dat: bool,
    pub icon_media_key: Option<String>,
    pub game_mode: Option<String>,
    pub mc_version_name: Option<String>,
    pub hardcore: bool,
    pub modified_at_ms: SafeJsUint,
    pub size_bytes: SafeJsUint,
}

#[derive(Debug, Clone)]
pub struct ExtractedWorldResult {
    pub world_folder_name: String,
    pub world_dir: PathBuf,
    /// Temporary files for any companion resourcepack `.zip`s found in the outer wrapper
    pub companion_pack_temps: Vec<(String, PathBuf)>,
}

/// Validates a relative archive entry path against Zip-Slip (`..`, absolute root, drive prefix),
/// trailing spaces/dots (which Windows silently strips), and all 28 Windows reserved device names
/// (`CON`, `CON .txt`, `NUL`, `AUX`, `COM1`..`LPT9`).
pub fn is_safe_archive_rel_path(rel: &str) -> bool {
    let normalized = rel.replace('\\', "/");
    if normalized.is_empty() || normalized.starts_with('/') {
        return false;
    }
    let mut has_normal = false;
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(seg) => {
                has_normal = true;
                let s = seg.to_string_lossy();
                if s.is_empty()
                    || s == "."
                    || s == ".."
                    || s.chars().any(|c| {
                        c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')
                    })
                    || s.ends_with(' ')
                    || s.ends_with('.')
                {
                    return false;
                }
                let stem = s
                    .split('.')
                    .next()
                    .unwrap_or(&s)
                    .trim()
                    .to_ascii_uppercase();
                if WINDOWS_RESERVED_DEVICE_NAMES.contains(&stem.as_str()) {
                    return false;
                }
            }
            Component::CurDir => return false,
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    has_normal
}

/// Analyzes ZIP central directory entry names for nested world saves (`depth <= 4` containing
/// `level.dat`), rejecting any archive with Zip-Slip path traversal entries (`WorldArchivePeeler`).
pub fn analyze_nested_world_archive(
    archive_stem: &str,
    raw_entry_names: &[&str],
) -> Option<WorldArchivePeelPlan> {
    let mut sanitized_entries = Vec::with_capacity(raw_entry_names.len());
    for &raw in raw_entry_names {
        let normalized = raw.replace('\\', "/");
        if !is_safe_archive_rel_path(&normalized) {
            return None;
        }
        sanitized_entries.push(normalized);
    }

    let mut candidate_roots: BTreeSet<String> = BTreeSet::new();
    for entry in &sanitized_entries {
        if entry.eq_ignore_ascii_case("level.dat") {
            candidate_roots.insert(String::new());
        } else if let Some(prefix) = strip_case_insensitive_suffix(entry, "/level.dat") {
            let depth = prefix.split('/').count();
            if depth <= 4 {
                candidate_roots.insert(format!("{prefix}/"));
            }
        }
    }

    let world_prefix = candidate_roots.into_iter().min_by_key(|p| p.len())?;
    let trimmed = world_prefix.trim_end_matches('/');
    let raw_name = if trimmed.is_empty() {
        archive_stem
    } else {
        trimmed.rsplit('/').next().unwrap_or(archive_stem)
    };
    let suggested_name = sanitize_folder_name(raw_name);

    let mut companion_packs = Vec::new();
    let mut readmes = Vec::new();
    // Only archives with a non-empty outer wrapper folder (`!world_prefix.is_empty()`) can have
    // outer companion packs; when `level.dat` sits at archive root, `datapacks/*.zip` and
    // `resources.zip` belong INSIDE the world save and MUST NOT be stripped out!
    if !world_prefix.is_empty() {
        for entry in &sanitized_entries {
            if entry.starts_with(&world_prefix) {
                continue;
            }
            let lower = entry.to_ascii_lowercase();
            if lower.ends_with(".zip") {
                companion_packs.push(entry.clone());
            } else if lower.ends_with(".txt") || lower.ends_with(".md") {
                readmes.push(entry.clone());
            }
        }
    }

    Some(WorldArchivePeelPlan {
        internal_world_root_prefix: world_prefix,
        suggested_world_folder_name: suggested_name,
        companion_resourcepack_entries: companion_packs,
        readme_entries: readmes,
    })
}

/// Safely peels and extracts a nested world archive into a hidden staging directory first
/// (enforcing a 16 GiB Zip-Bomb ceiling and full rollback on any error), then atomically renames
/// into `<game_dir>/saves/<unique_name>` (NEVER overwrites an existing player save!).
pub fn extract_peeled_world_archive(
    archive_path: &Path,
    saves_dir: &Path,
    staging_tmp_dir: &Path,
    plan: &WorldArchivePeelPlan,
) -> AppResult<ExtractedWorldResult> {
    fs::create_dir_all(saves_dir).map_err(|e| AppError::io("创建 saves 存档目录", e))?;
    let staging_dir = saves_dir.join(format!(".morph_world_stage_{}", Uuid::now_v7().simple()));
    fs::create_dir_all(&staging_dir).map_err(|e| AppError::io("创建存档暂存目录", e))?;
    mark_staging_dir_hidden(&staging_dir);

    struct WorldStageGuard {
        staging_dir: Option<PathBuf>,
        companion_temps: Vec<PathBuf>,
    }
    impl Drop for WorldStageGuard {
        fn drop(&mut self) {
            if let Some(dir) = self.staging_dir.take() {
                let _ = fs::remove_dir_all(dir);
            }
            for tmp in self.companion_temps.drain(..) {
                let _ = fs::remove_file(tmp);
            }
        }
    }
    let mut guard = WorldStageGuard {
        staging_dir: Some(staging_dir.clone()),
        companion_temps: Vec::new(),
    };

    let f = File::open(archive_path)
        .map_err(|e| AppError::io(format!("打开地图存档包 {}", archive_path.display()), e))?;
    let mut archive = ZipArchive::new(BufReader::new(f))
        .map_err(|e| AppError::Validation(format!("地图压缩包读取失败: {e}")))?;

    let mut companion_temps = Vec::new();
    let mut extracted_total = 0u64;
    let prefix = &plan.internal_world_root_prefix;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| AppError::Validation(format!("读取地图归档条目失败: {e}")))?;
        if entry
            .unix_mode()
            .is_some_and(|mode| (mode & 0o170_000) == 0o120_000)
        {
            return Err(AppError::Validation(
                "安全拦截：地图压缩包内包含符号链接条目".to_string(),
            ));
        }
        let norm = decode_zip_name_bytes(entry.name_raw());
        if !is_safe_archive_rel_path(&norm) {
            return Err(AppError::Validation(format!(
                "安全拦截：地图压缩包内检测到非法路径穿越条目 ({norm})"
            )));
        }

        // Check if this is an outer companion resourcepack `.zip`
        if plan.companion_resourcepack_entries.contains(&norm) && !entry.is_dir() {
            fs::create_dir_all(staging_tmp_dir).map_err(|e| AppError::io("创建临时目录", e))?;
            let fname = Path::new(&norm)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("companion_pack.zip")
                .to_string();
            let tmp_pack =
                staging_tmp_dir.join(format!("comp_{}_{fname}", Uuid::now_v7().simple()));
            guard.companion_temps.push(tmp_pack.clone());
            let mut out = File::create(&tmp_pack).map_err(|e| AppError::io("提取伴生材质包", e))?;
            let remaining = MAX_WORLD_EXTRACT_BYTES.saturating_sub(extracted_total);
            let written = io::copy(
                &mut (&mut entry).take(remaining.saturating_add(1)),
                &mut out,
            )
            .map_err(|e| AppError::io("写入伴生材质包", e))?;
            extracted_total = extracted_total.saturating_add(written);
            if extracted_total > MAX_WORLD_EXTRACT_BYTES {
                return Err(AppError::Validation(
                    "安全拦截：地图压缩包解压总体积超过 16 GiB 上限（疑似压缩炸弹）".to_string(),
                ));
            }
            companion_temps.push((fname, tmp_pack));
            continue;
        }

        let Some(rel_in_world) = (if prefix.is_empty() {
            Some(norm.as_str())
        } else {
            norm.strip_prefix(prefix.as_str())
        }) else {
            continue;
        };

        let rel_clean = rel_in_world.trim_start_matches('/');
        if rel_clean.is_empty() {
            continue;
        }
        if !is_safe_archive_rel_path(rel_clean) {
            return Err(AppError::Validation(format!(
                "压缩包内存在非法路径 ({rel_clean})"
            )));
        }

        let out_path = staging_dir.join(rel_clean);
        if entry.is_dir() || norm.ends_with('/') {
            fs::create_dir_all(&out_path).map_err(|e| AppError::io("创建存档子目录", e))?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| AppError::io("创建存档父目录", e))?;
            }
            let mut out = File::create(&out_path).map_err(|e| AppError::io("写出存档文件", e))?;
            let remaining = MAX_WORLD_EXTRACT_BYTES.saturating_sub(extracted_total);
            let written = io::copy(
                &mut (&mut entry).take(remaining.saturating_add(1)),
                &mut out,
            )
            .map_err(|e| AppError::io("解压存档条目", e))?;
            extracted_total = extracted_total.saturating_add(written);
            if extracted_total > MAX_WORLD_EXTRACT_BYTES {
                return Err(AppError::Validation(
                    "安全拦截：地图压缩包解压总体积超过 16 GiB 上限（疑似压缩炸弹）".to_string(),
                ));
            }
        }
    }

    let (final_name, final_dir) =
        allocate_non_colliding_world_dir(saves_dir, &plan.suggested_world_folder_name);
    atomic_rename_with_backoff(&staging_dir, &final_dir)?;
    guard.staging_dir = None;
    guard.companion_temps.clear();

    Ok(ExtractedWorldResult {
        world_folder_name: final_name,
        world_dir: final_dir,
        companion_pack_temps: companion_temps,
    })
}

/// Copies an already-unzipped local world folder into `<game_dir>/saves/<unique_name>`
/// without following symlinks and without ever overwriting existing saves.
pub fn copy_world_folder_to_saves(
    src_world_dir: &Path,
    saves_dir: &Path,
) -> AppResult<ExtractedWorldResult> {
    fs::create_dir_all(saves_dir).map_err(|e| AppError::io("创建 saves 存档目录", e))?;
    let canon_src =
        dunce::canonicalize(src_world_dir).map_err(|e| AppError::io("解析源存档目录路径", e))?;
    let canon_saves =
        dunce::canonicalize(saves_dir).map_err(|e| AppError::io("解析 saves 目录路径", e))?;
    if canon_saves.starts_with(&canon_src) {
        return Err(AppError::Validation(
            "不能将存档目录的父目录或 saves 目录本身导入为存档（会导致递归循环复制）".to_string(),
        ));
    }
    let raw_name = src_world_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("ImportedWorld");
    let clean_name = sanitize_folder_name(raw_name);
    let (final_name, final_dir) = allocate_non_colliding_world_dir(saves_dir, &clean_name);
    copy_dir_no_symlinks(src_world_dir, &final_dir)?;
    Ok(ExtractedWorldResult {
        world_folder_name: final_name,
        world_dir: final_dir,
        companion_pack_temps: Vec::new(),
    })
}

/// Lists existing singleplayer worlds in `<game_dir>/saves/` (standalone synchronous version).
pub fn list_instance_saves(saves_dir: &Path) -> Vec<WorldSaveSummaryDto> {
    let Ok(entries) = fs::read_dir(saves_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            continue;
        }
        let folder_name = entry.file_name().to_string_lossy().to_string();
        let level_dat = path.join("level.dat");
        let level_old = path.join("level.dat_old");
        let active_level = if level_dat.is_file() {
            Some(level_dat)
        } else if level_old.is_file() {
            Some(level_old)
        } else {
            None
        };
        let has_level_dat = active_level.is_some();
        let nbt = active_level
            .as_deref()
            .and_then(parse_level_dat_summary)
            .unwrap_or_default();
        let modified_ms = active_level
            .as_deref()
            .and_then(|p| fs::metadata(p).ok())
            .or_else(|| fs::metadata(&path).ok())
            .and_then(|m| m.modified().ok())
            .map(system_time_to_ms)
            .or(nbt.last_played_ms)
            .unwrap_or(0)
            .max(0) as u64;
        let size_bytes = compute_dir_size_bounded(&path, 5_000);
        let display_name = nbt
            .level_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| folder_name.clone());
        out.push(WorldSaveSummaryDto {
            folder_name,
            display_name,
            path: dunce::simplified(&path).display().to_string(),
            has_level_dat,
            icon_media_key: None,
            game_mode: nbt.game_mode_label,
            mc_version_name: nbt.mc_version_name,
            hardcore: nbt.hardcore,
            modified_at_ms: SafeJsUint::new_saturating(modified_ms),
            size_bytes: SafeJsUint::new_saturating(size_bytes),
        });
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.modified_at_ms.get()));
    out
}

fn allocate_non_colliding_world_dir(saves_dir: &Path, base_name: &str) -> (String, PathBuf) {
    let candidate = saves_dir.join(base_name);
    if !candidate.exists() {
        return (base_name.to_string(), candidate);
    }
    for n in 2..=999u32 {
        let next_name = format!("{base_name} ({n})");
        let next_path = saves_dir.join(&next_name);
        if !next_path.exists() {
            return (next_name, next_path);
        }
    }
    let fallback = format!("{base_name}_{}", Uuid::now_v7().simple());
    let path = saves_dir.join(&fallback);
    (fallback, path)
}

fn sanitize_folder_name(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty()
        || WINDOWS_RESERVED_DEVICE_NAMES.contains(&trimmed.to_ascii_uppercase().as_str())
    {
        "ImportedWorld".to_string()
    } else {
        trimmed.to_string()
    }
}

fn strip_case_insensitive_suffix<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if s.len() >= suffix.len() {
        let split_at = s.len() - suffix.len();
        if s.is_char_boundary(split_at) && s[split_at..].eq_ignore_ascii_case(suffix) {
            return Some(&s[..split_at]);
        }
    }
    None
}

fn copy_dir_no_symlinks(src: &Path, dst: &Path) -> AppResult<()> {
    fs::create_dir_all(dst).map_err(|e| AppError::io("创建存档目标目录", e))?;
    for entry in fs::read_dir(src).map_err(|e| AppError::io("遍历源存档目录", e))? {
        let entry = entry.map_err(|e| AppError::io("读取存档目录条目", e))?;
        let sp = entry.path();
        let meta = fs::symlink_metadata(&sp).map_err(|e| AppError::io("读取条目属性", e))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let dp = dst.join(entry.file_name());
        if meta.is_dir() {
            copy_dir_no_symlinks(&sp, &dp)?;
        } else if meta.is_file() {
            fs::copy(&sp, &dp).map_err(|e| AppError::io("复制存档文件", e))?;
            let _ = unseal_file_writable(&dp);
        }
    }
    Ok(())
}

pub(crate) fn compute_dir_size_bounded(dir: &Path, max_files: usize) -> u64 {
    let mut stack = vec![dir.to_path_buf()];
    let mut total = 0u64;
    let mut seen = 0usize;
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(p);
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
                seen += 1;
                if seen >= max_files {
                    return total;
                }
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn world_archive_peeler_strips_nested_folders_blocks_zip_slip_and_extracts_companion_pack() {
        // 1. Zip-Slip attack MUST be rejected outright
        assert!(analyze_nested_world_archive("evil", &["../evil/level.dat"]).is_none());
        assert!(analyze_nested_world_archive("evil", &["CON/level.dat"]).is_none());

        // 2. Real 3-layer nested Chinese netdisk pack + companion resourcepack.zip
        let dir = tempfile::tempdir().expect("tempdir");
        let zip_path = dir.path().join("网盘惊变百日.zip");
        {
            let f = File::create(&zip_path).expect("create");
            let mut w = zip::ZipWriter::new(f);
            w.start_file("【必玩】惊变百日v2/说明.txt", SimpleFileOptions::default())
                .unwrap();
            w.write_all(b"readme").unwrap();
            w.start_file(
                "【必玩】惊变百日v2/配套材质包.zip",
                SimpleFileOptions::default(),
            )
            .unwrap();
            w.write_all(b"PK\x03\x04FAKEPACK").unwrap();
            w.start_file(
                "【必玩】惊变百日v2/存档本体/MySkyblock/level.dat",
                SimpleFileOptions::default(),
            )
            .unwrap();
            w.write_all(b"LEVELDATA").unwrap();
            w.start_file(
                "【必玩】惊变百日v2/存档本体/MySkyblock/region/r.0.0.mca",
                SimpleFileOptions::default(),
            )
            .unwrap();
            w.write_all(b"CHUNKDATA").unwrap();
            w.finish().unwrap();
        }

        let plan = analyze_nested_world_archive(
            "网盘惊变百日",
            &[
                "【必玩】惊变百日v2/说明.txt",
                "【必玩】惊变百日v2/配套材质包.zip",
                "【必玩】惊变百日v2/存档本体/MySkyblock/level.dat",
                "【必玩】惊变百日v2/存档本体/MySkyblock/region/r.0.0.mca",
            ],
        )
        .expect("peel plan");
        assert_eq!(
            plan.internal_world_root_prefix,
            "【必玩】惊变百日v2/存档本体/MySkyblock/"
        );
        assert_eq!(plan.suggested_world_folder_name, "MySkyblock");
        assert_eq!(plan.companion_resourcepack_entries.len(), 1);

        let saves_dir = dir.path().join("saves");
        let tmp_dir = dir.path().join("tmp");
        // Seed an existing `MySkyblock` world to verify non-destructive ` (2)` renaming!
        fs::create_dir_all(saves_dir.join("MySkyblock")).unwrap();
        fs::write(
            saves_dir.join("MySkyblock/level.dat"),
            b"EXISTING_PLAYER_SAVE",
        )
        .unwrap();

        let extracted =
            extract_peeled_world_archive(&zip_path, &saves_dir, &tmp_dir, &plan).expect("extract");
        assert_eq!(extracted.world_folder_name, "MySkyblock (2)");
        assert_eq!(
            fs::read(saves_dir.join("MySkyblock/level.dat")).unwrap(),
            b"EXISTING_PLAYER_SAVE"
        );
        assert_eq!(
            fs::read(extracted.world_dir.join("level.dat")).unwrap(),
            b"LEVELDATA"
        );
        assert_eq!(extracted.companion_pack_temps.len(), 1);
    }
}
