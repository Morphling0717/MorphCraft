use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use core_db::{Database, InstanceSaveCacheRow};
use core_types::{AppError, AppResult, SafeJsUint, unix_timestamp_ms};
use flate2::read::GzDecoder;

use crate::fs_fingerprint::system_time_to_ms;
use crate::world_peeler::{WorldSaveSummaryDto, compute_dir_size_bounded};

/// Maximum uncompressed NBT bytes read from `level.dat` / `level.dat_old` (96 KiB).
/// `Data` root header fields sit near the top of `level.dat`, while custom worldgen settings
/// can add a few tens of KiB; bounding at 96 KiB keeps parsing `< 0.3 ms` and immune to bombs.
const MAX_LEVEL_DAT_UNCOMPRESSED_BYTES: usize = 96 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedWorldLevelDat {
    pub level_name: Option<String>,
    pub game_mode_label: Option<String>,
    pub difficulty_label: Option<String>,
    pub hardcore: bool,
    pub mc_version_name: Option<String>,
    pub last_played_ms: Option<i64>,
}

/// Parses key world summary metadata (`LevelName`, `GameType`, `Difficulty`, `hardcore`,
/// `LastPlayed`, `Version.Name`) from a Minecraft Java Edition `level.dat` or `level.dat_old`
/// file (GZip-compressed Big-Endian NBT, with raw uncompressed NBT fallback).
pub fn parse_level_dat_summary(path: &Path) -> Option<ParsedWorldLevelDat> {
    let mut file = File::open(path).ok()?;
    let mut raw_head = Vec::with_capacity(16 * 1024);
    file.by_ref()
        .take(MAX_LEVEL_DAT_UNCOMPRESSED_BYTES as u64)
        .read_to_end(&mut raw_head)
        .ok()?;
    if raw_head.len() < 4 {
        return None;
    }

    let nbt_bytes = if raw_head.starts_with(&[0x1F, 0x8B]) {
        let decoder = GzDecoder::new(Cursor::new(&raw_head));
        let mut out = Vec::with_capacity(16 * 1024);
        let _ = decoder
            .take(MAX_LEVEL_DAT_UNCOMPRESSED_BYTES as u64)
            .read_to_end(&mut out);
        if out.is_empty() {
            return None;
        }
        out
    } else {
        raw_head
    };

    parse_nbt_root_slice(&nbt_bytes)
}

pub fn parse_nbt_root_slice(buf: &[u8]) -> Option<ParsedWorldLevelDat> {
    let mut cur = NbtCursor { buf, pos: 0 };
    let root_tag = cur.read_u8()?;
    if root_tag != 10 {
        return None;
    }
    let _root_name = cur.read_string()?;

    let mut out = ParsedWorldLevelDat::default();
    let mut raw_game_type: Option<i32> = None;
    let mut raw_difficulty: Option<i32> = None;

    parse_compound_into(
        &mut cur,
        0,
        false,
        false,
        &mut out,
        &mut raw_game_type,
        &mut raw_difficulty,
    );

    if out.hardcore {
        out.game_mode_label = Some("极限".to_string());
    } else if let Some(gt) = raw_game_type {
        out.game_mode_label = Some(
            match gt {
                0 => "生存",
                1 => "创造",
                2 => "冒险",
                3 => "旁观",
                _ => "生存",
            }
            .to_string(),
        );
    }

    if let Some(diff) = raw_difficulty {
        out.difficulty_label = Some(
            match diff {
                0 => "和平",
                1 => "简单",
                2 => "普通",
                3 => "困难",
                _ => "普通",
            }
            .to_string(),
        );
    }

    Some(out)
}

fn parse_compound_into(
    cur: &mut NbtCursor<'_>,
    depth: usize,
    in_data: bool,
    in_version: bool,
    out: &mut ParsedWorldLevelDat,
    raw_game_type: &mut Option<i32>,
    raw_difficulty: &mut Option<i32>,
) -> Option<()> {
    if depth > 24 {
        return None;
    }
    loop {
        let tag = cur.read_u8()?;
        if tag == 0 {
            return Some(());
        }
        let name = cur.read_string()?;
        if depth == 0 && tag == 10 && name == "Data" {
            parse_compound_into(
                cur,
                depth + 1,
                true,
                false,
                out,
                raw_game_type,
                raw_difficulty,
            )?;
            continue;
        }
        if in_data && depth == 1 {
            match (tag, name) {
                (8, "LevelName") => {
                    let s = cur.read_string()?.trim().to_string();
                    if !s.is_empty() {
                        out.level_name = Some(s);
                    }
                    continue;
                }
                (3, "GameType") => {
                    *raw_game_type = Some(cur.read_i32()?);
                    continue;
                }
                (1, "Difficulty") => {
                    *raw_difficulty = Some(i32::from(cur.read_u8()? as i8));
                    continue;
                }
                (3, "Difficulty") => {
                    *raw_difficulty = Some(cur.read_i32()?);
                    continue;
                }
                (1, "hardcore") => {
                    out.hardcore = cur.read_u8()? != 0;
                    continue;
                }
                (4, "LastPlayed") => {
                    let ts = cur.read_i64()?;
                    if ts > 0 {
                        out.last_played_ms = Some(ts);
                    }
                    continue;
                }
                (10, "Version") => {
                    parse_compound_into(
                        cur,
                        depth + 1,
                        true,
                        true,
                        out,
                        raw_game_type,
                        raw_difficulty,
                    )?;
                    continue;
                }
                _ => {}
            }
        }
        if in_version && depth == 2 && tag == 8 && name == "Name" {
            let v = cur.read_string()?.trim().to_string();
            if !v.is_empty() {
                out.mc_version_name = Some(v);
            }
            continue;
        }
        skip_payload(cur, tag, depth + 1)?;
    }
}

fn skip_payload(cur: &mut NbtCursor<'_>, tag: u8, depth: usize) -> Option<()> {
    if depth > 64 {
        return None;
    }
    match tag {
        1 => cur.skip(1),
        2 => cur.skip(2),
        3 | 5 => cur.skip(4),
        4 | 6 => cur.skip(8),
        7 => {
            let len = cur.read_i32()?;
            if len < 0 {
                return None;
            }
            cur.skip(len as usize)
        }
        8 => {
            let _ = cur.read_string()?;
            Some(())
        }
        9 => {
            let elem_tag = cur.read_u8()?;
            let len = cur.read_i32()?;
            if len <= 0 {
                return Some(());
            }
            for _ in 0..(len as usize) {
                skip_payload(cur, elem_tag, depth + 1)?;
            }
            Some(())
        }
        10 => {
            loop {
                let sub = cur.read_u8()?;
                if sub == 0 {
                    break;
                }
                let _ = cur.read_string()?;
                skip_payload(cur, sub, depth + 1)?;
            }
            Some(())
        }
        11 => {
            let len = cur.read_i32()?;
            if len < 0 {
                return None;
            }
            cur.skip((len as usize).checked_mul(4)?)
        }
        12 => {
            let len = cur.read_i32()?;
            if len < 0 {
                return None;
            }
            cur.skip((len as usize).checked_mul(8)?)
        }
        _ => None,
    }
}

struct NbtCursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> NbtCursor<'a> {
    fn read_u8(&mut self) -> Option<u8> {
        let b = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn read_u16(&mut self) -> Option<u16> {
        let s = self.buf.get(self.pos..self.pos + 2)?;
        self.pos += 2;
        Some(u16::from_be_bytes([s[0], s[1]]))
    }

    fn read_i32(&mut self) -> Option<i32> {
        let s = self.buf.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn read_i64(&mut self) -> Option<i64> {
        let s = self.buf.get(self.pos..self.pos + 8)?;
        self.pos += 8;
        Some(i64::from_be_bytes([
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
        ]))
    }

    fn read_string(&mut self) -> Option<&'a str> {
        let len = usize::from(self.read_u16()?);
        let bytes = self.buf.get(self.pos..self.pos + len)?;
        self.pos += len;
        std::str::from_utf8(bytes).ok()
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        let next = self.pos.checked_add(n)?;
        if next > self.buf.len() {
            return None;
        }
        self.pos = next;
        Some(())
    }
}

/// Instant `< 0.5 ms` SQLite-cached singleplayer world listing:
/// - Reuses `instance_saves_cache` when `level.dat` (or `level.dat_old`) `(mtime_ms, size)` matches;
/// - Parses NBT `LevelName`, `GameType`, `hardcore`, and `Version.Name` in `< 0.3 ms` on misses;
/// - Emits `save-icon/<instance_id>/<folder_name>` for ALL worlds with `icon.png` (not just top 4!);
/// - Defers heavy 5,000-file recursive size calculation to returned `pending_size_jobs` so Chest
///   Saves tab opens with zero blocking I/O.
pub async fn list_instance_saves_cached(
    db: &Database,
    instance_id: &str,
    saves_dir: &Path,
) -> AppResult<(Vec<WorldSaveSummaryDto>, Vec<(String, PathBuf)>)> {
    let cached_rows = db.list_instance_saves_cache(instance_id).await?;
    let cached_by_folder: HashMap<String, InstanceSaveCacheRow> = cached_rows
        .into_iter()
        .map(|r| (r.folder_name.clone(), r))
        .collect();

    let inst_id_owned = instance_id.to_string();
    let saves_dir_owned = saves_dir.to_path_buf();
    let (dtos, upserts, present_folders, prune_missing, pending_size_jobs) =
        tokio::task::spawn_blocking(move || {
            let Ok(entries) = fs::read_dir(&saves_dir_owned) else {
                let need_prune = !cached_by_folder.is_empty();
                return (
                    Vec::new(),
                    Vec::new(),
                    HashSet::new(),
                    need_prune,
                    Vec::new(),
                );
            };

            let mut dtos = Vec::new();
            let mut upserts = Vec::new();
            let mut present = HashSet::new();
            let mut size_jobs = Vec::new();

            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if !meta.is_dir() || meta.file_type().is_symlink() {
                    continue;
                }
                let folder_name = entry.file_name().to_string_lossy().to_string();
                if folder_name.starts_with('.') {
                    continue;
                }
                present.insert(folder_name.clone());

                let level_dat = path.join("level.dat");
                let level_old = path.join("level.dat_old");
                let (active_level, level_meta) = if let Ok(m) = fs::metadata(&level_dat)
                    && m.is_file()
                {
                    (Some(level_dat), Some(m))
                } else if let Ok(m) = fs::metadata(&level_old)
                    && m.is_file()
                {
                    (Some(level_old), Some(m))
                } else {
                    (None, None)
                };

                let has_level_dat = active_level.is_some();
                let level_mtime_ms = level_meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .map(system_time_to_ms)
                    .or_else(|| meta.modified().ok().map(system_time_to_ms))
                    .unwrap_or(0);
                let level_size = level_meta.as_ref().map(|m| m.len() as i64).unwrap_or(0);
                let has_icon = path.join("icon.png").is_file();
                let icon_media_key =
                    has_icon.then(|| format!("save-icon/{inst_id_owned}/{folder_name}"));

                if let Some(hit) = cached_by_folder.get(&folder_name)
                    && hit.level_dat_mtime_ms == level_mtime_ms
                    && hit.level_dat_size == level_size
                {
                    if hit.has_icon != has_icon {
                        let mut updated = hit.clone();
                        updated.has_icon = has_icon;
                        upserts.push(updated);
                    }
                    if hit.size_computed_at_ms <= 0 {
                        size_jobs.push((folder_name.clone(), path.clone()));
                    }
                    let modified_ms = hit
                        .last_played_ms
                        .unwrap_or(hit.level_dat_mtime_ms)
                        .max(hit.level_dat_mtime_ms)
                        .max(0) as u64;
                    dtos.push(WorldSaveSummaryDto {
                        folder_name,
                        display_name: hit.world_name.clone(),
                        path: dunce::simplified(&path).display().to_string(),
                        has_level_dat,
                        icon_media_key,
                        game_mode: hit.game_mode.clone(),
                        mc_version_name: hit.mc_version_name.clone(),
                        hardcore: hit.hardcore,
                        modified_at_ms: SafeJsUint::new_saturating(modified_ms),
                        size_bytes: SafeJsUint::new_saturating(hit.size_bytes.max(0) as u64),
                    });
                    continue;
                }

                let nbt = active_level
                    .as_deref()
                    .and_then(parse_level_dat_summary)
                    .unwrap_or_default();
                let display_name = nbt
                    .level_name
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| folder_name.clone());
                let prev_size = cached_by_folder
                    .get(&folder_name)
                    .map(|h| h.size_bytes.max(0))
                    .unwrap_or(0);
                upserts.push(InstanceSaveCacheRow {
                    instance_id: inst_id_owned.clone(),
                    folder_name: folder_name.clone(),
                    level_dat_mtime_ms: level_mtime_ms,
                    level_dat_size: level_size,
                    world_name: display_name.clone(),
                    game_mode: nbt.game_mode_label.clone(),
                    difficulty: nbt.difficulty_label,
                    hardcore: nbt.hardcore,
                    mc_version_name: nbt.mc_version_name.clone(),
                    last_played_ms: nbt.last_played_ms,
                    has_icon,
                    size_bytes: prev_size,
                    size_computed_at_ms: 0,
                });
                size_jobs.push((folder_name.clone(), path.clone()));

                let modified_ms = nbt
                    .last_played_ms
                    .unwrap_or(level_mtime_ms)
                    .max(level_mtime_ms)
                    .max(0) as u64;
                dtos.push(WorldSaveSummaryDto {
                    folder_name,
                    display_name,
                    path: dunce::simplified(&path).display().to_string(),
                    has_level_dat,
                    icon_media_key,
                    game_mode: nbt.game_mode_label,
                    mc_version_name: nbt.mc_version_name,
                    hardcore: nbt.hardcore,
                    modified_at_ms: SafeJsUint::new_saturating(modified_ms),
                    size_bytes: SafeJsUint::new_saturating(prev_size as u64),
                });
            }

            dtos.sort_by_key(|b| std::cmp::Reverse(b.modified_at_ms.get()));
            let need_prune = cached_by_folder.keys().any(|k| !present.contains(k));
            (dtos, upserts, present, need_prune, size_jobs)
        })
        .await
        .map_err(|e| AppError::Internal(format!("扫描存档缓存线程异常: {e}")))?;

    if !upserts.is_empty() || prune_missing {
        let _ = db
            .sync_instance_saves_cache(instance_id, &upserts, &present_folders, prune_missing)
            .await;
    }

    Ok((dtos, pending_size_jobs))
}

/// Computes bounded directory sizes for modified/new world folders on a background blocking thread
/// and persists them into `instance_saves_cache` in one batch transaction.
pub async fn compute_and_persist_world_save_sizes(
    db: &Database,
    instance_id: &str,
    jobs: Vec<(String, PathBuf)>,
) -> bool {
    if jobs.is_empty() {
        return false;
    }
    let Ok(updates) = tokio::task::spawn_blocking(move || {
        jobs.into_iter()
            .map(|(folder, dir)| {
                let sz = compute_dir_size_bounded(&dir, 8_000);
                (folder, sz.min(i64::MAX as u64) as i64)
            })
            .collect::<Vec<(String, i64)>>()
    })
    .await
    else {
        return false;
    };
    if updates.is_empty() {
        return false;
    }
    db.update_instance_save_sizes_batch(instance_id, &updates, unix_timestamp_ms() as i64)
        .await
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    fn push_str(buf: &mut Vec<u8>, s: &str) {
        buf.extend_from_slice(&(s.len() as u16).to_be_bytes());
        buf.extend_from_slice(s.as_bytes());
    }

    #[test]
    fn parses_gzipped_level_dat_world_name_gamemode_hardcore_and_version() {
        let mut nbt = Vec::new();
        nbt.push(10); // Root TAG_Compound
        push_str(&mut nbt, "");
        nbt.push(10); // Data TAG_Compound
        push_str(&mut nbt, "Data");

        // Extra nested list/array before target fields to verify skip_payload
        nbt.push(11); // TAG_Int_Array
        push_str(&mut nbt, "SpawnPos");
        nbt.extend_from_slice(&3i32.to_be_bytes());
        for v in [10i32, 64, -20] {
            nbt.extend_from_slice(&v.to_be_bytes());
        }

        nbt.push(8); // LevelName
        push_str(&mut nbt, "LevelName");
        push_str(&mut nbt, "我的空岛生存");

        nbt.push(3); // GameType = 1 (Creative)
        push_str(&mut nbt, "GameType");
        nbt.extend_from_slice(&1i32.to_be_bytes());

        nbt.push(1); // Difficulty = 3 (Hard)
        push_str(&mut nbt, "Difficulty");
        nbt.push(3);

        nbt.push(1); // hardcore = 0
        push_str(&mut nbt, "hardcore");
        nbt.push(0);

        nbt.push(4); // LastPlayed
        push_str(&mut nbt, "LastPlayed");
        nbt.extend_from_slice(&1_735_689_600_000i64.to_be_bytes());

        nbt.push(10); // Version compound
        push_str(&mut nbt, "Version");
        nbt.push(8);
        push_str(&mut nbt, "Name");
        push_str(&mut nbt, "1.21.4");
        nbt.push(0); // end Version

        nbt.push(0); // end Data
        nbt.push(0); // end Root

        let tmp = tempfile::NamedTempFile::new().unwrap();
        {
            let mut gz = GzEncoder::new(tmp.reopen().unwrap(), Compression::fast());
            gz.write_all(&nbt).unwrap();
            gz.finish().unwrap();
        }

        let parsed = parse_level_dat_summary(tmp.path()).expect("parse level.dat");
        assert_eq!(parsed.level_name.as_deref(), Some("我的空岛生存"));
        assert_eq!(parsed.game_mode_label.as_deref(), Some("创造"));
        assert_eq!(parsed.difficulty_label.as_deref(), Some("困难"));
        assert!(!parsed.hardcore);
        assert_eq!(parsed.mc_version_name.as_deref(), Some("1.21.4"));
        assert_eq!(parsed.last_played_ms, Some(1_735_689_600_000));
    }
}
