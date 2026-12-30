use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use core_storage::unlink_cas_entry;
use core_types::{AppError, AppResult, unix_timestamp_ms};

use crate::crash_analyzer::has_valid_gzip_stream;
use crate::crash_analyzer::types::FixExecutionResultDto;

pub(super) fn exec_soft_reset_render_packs(
    game_dir: &Path,
    disable_shaderpack: bool,
    clear_resourcepacks: bool,
    auto_relaunch: bool,
) -> FixExecutionResultDto {
    let details =
        soft_reset_render_packs_on_disk(game_dir, disable_shaderpack, clear_resourcepacks);
    FixExecutionResultDto {
        applied_summary: "已关闭光影/资源包设置（未删除文件）".to_string(),
        created_snapshot_id: None,
        should_relaunch: auto_relaunch,
        details,
    }
}

pub(super) fn exec_reset_corrupted_config_files(
    game_dir: &Path,
    relative_paths: &[String],
    scan_null_byte_tomls: bool,
    backup_old: bool,
    auto_relaunch: bool,
) -> AppResult<FixExecutionResultDto> {
    let repaired =
        reset_corrupted_configs_safely(game_dir, relative_paths, scan_null_byte_tomls, backup_old)
            .map_err(|e| AppError::io("备份并重置损坏配置文件", e))?;
    let details: Vec<String> = repaired
        .iter()
        .map(|p| format!("已备份重置 {}", p.display()))
        .collect();
    Ok(FixExecutionResultDto {
        applied_summary: format!("已安全备份并重置 {} 个损坏配置文件", details.len()),
        created_snapshot_id: None,
        should_relaunch: auto_relaunch,
        details,
    })
}

pub(super) fn exec_restore_world_level_dat_from_old(
    game_dir: &Path,
    world_folder_name: &str,
) -> AppResult<FixExecutionResultDto> {
    let restored = restore_world_level_dat_from_old(game_dir, world_folder_name)?;
    Ok(FixExecutionResultDto {
        applied_summary: format!("已使用 level.dat_old 成功抢救存档「{world_folder_name}」！"),
        created_snapshot_id: None,
        should_relaunch: false,
        details: vec![restored],
    })
}

/// Safely locates and backs up corrupted configs across `config/`, `defaultconfigs/`, AND
/// single-player `saves/*/serverconfig/`.
pub fn reset_corrupted_configs_safely(
    game_dir: &Path,
    explicit_file_names: &[String],
    scan_null_byte_tomls: bool,
    backup_old: bool,
) -> std::io::Result<Vec<PathBuf>> {
    let canonical_game_dir = dunce::canonicalize(game_dir)?;
    let mut candidate_paths = Vec::new();

    for name in explicit_file_names {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let direct = game_dir.join(trimmed);
        if direct.is_file() {
            candidate_paths.push(direct);
        }
        if let Some(base_name) = Path::new(trimmed).file_name() {
            for sub in ["config", "defaultconfigs"] {
                let p = game_dir.join(sub).join(base_name);
                if p.is_file() {
                    candidate_paths.push(p);
                }
            }
            if let Ok(saves) = fs::read_dir(game_dir.join("saves")) {
                for world in saves.flatten() {
                    let srv_cfg = world.path().join("serverconfig").join(base_name);
                    if srv_cfg.is_file() {
                        candidate_paths.push(srv_cfg);
                    }
                }
            }
        }
    }

    if scan_null_byte_tomls {
        let mut dirs_to_scan = vec![game_dir.join("config"), game_dir.join("defaultconfigs")];
        if let Ok(saves) = fs::read_dir(game_dir.join("saves")) {
            for world in saves.flatten() {
                dirs_to_scan.push(world.path().join("serverconfig"));
            }
        }
        for dir in dirs_to_scan {
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    let is_cfg_ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| matches!(e, "toml" | "cfg" | "json" | "json5"));
                    if is_cfg_ext && is_zero_or_null_corrupted_file(&p) {
                        candidate_paths.push(p);
                    }
                }
            }
        }
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut seen = HashSet::new();
    let mut repaired = Vec::new();

    for target in candidate_paths {
        let Ok(canon_target) = dunce::canonicalize(&target) else {
            continue;
        };
        if !canon_target.starts_with(&canonical_game_dir) || !seen.insert(canon_target.clone()) {
            continue;
        }
        let fname = canon_target
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        if fname.eq_ignore_ascii_case("level.dat") || fname.eq_ignore_ascii_case("level.dat_old") {
            continue;
        }
        if backup_old {
            let bak_path = canon_target.with_file_name(format!("{fname}.corrupted.{ts}.bak"));
            if fs::rename(&canon_target, &bak_path).is_ok() {
                repaired.push(canon_target);
            }
        } else if unlink_cas_entry(&canon_target, None).is_ok() {
            repaired.push(canon_target);
        }
    }
    Ok(repaired)
}

pub fn is_zero_or_null_corrupted_file(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let Ok(meta) = f.metadata() else {
        return false;
    };
    if meta.len() == 0 {
        return true;
    }
    let mut sample = [0u8; 256];
    let Ok(n) = f.read(&mut sample) else {
        return false;
    };
    n > 0 && sample[..n].iter().filter(|&&b| b == 0).count() * 2 >= n
}

/// Automates world save recovery: verifies complete GZIP integrity on `level.dat_old`,
/// backs up broken `level.dat` as `level.dat.corrupted.<ts>.bak`, and restores `level.dat`.
pub fn restore_world_level_dat_from_old(
    game_dir: &Path,
    world_folder_name: &str,
) -> AppResult<String> {
    if world_folder_name.is_empty()
        || world_folder_name.contains(['/', '\\', ':', '\0'])
        || world_folder_name == "."
        || world_folder_name == ".."
    {
        return Err(AppError::InvalidPath {
            path: world_folder_name.to_string(),
            reason: "非法存档文件夹名称".to_string(),
        });
    }
    let world_dir = game_dir.join("saves").join(world_folder_name);
    let old_dat = world_dir.join("level.dat_old");
    let cur_dat = world_dir.join("level.dat");

    if !old_dat.is_file() || !has_valid_gzip_stream(&old_dat) {
        return Err(AppError::Validation(format!(
            "存档「{world_folder_name}」缺少有效且完整的 GZIP 备份文件 level.dat_old，无法自动恢复。"
        )));
    }
    let ts = unix_timestamp_ms() / 1000;
    if cur_dat.is_file() {
        let bak = world_dir.join(format!("level.dat.corrupted.{ts}.bak"));
        fs::rename(&cur_dat, &bak).map_err(|e| AppError::io("备份损坏的 level.dat", e))?;
    }
    fs::copy(&old_dat, &cur_dat).map_err(|e| AppError::io("从 level.dat_old 恢复 level.dat", e))?;
    Ok(format!("{} -> {}", old_dat.display(), cur_dat.display()))
}

pub(super) fn soft_reset_render_packs_on_disk(
    game_dir: &Path,
    disable_shaderpack: bool,
    clear_resourcepacks: bool,
) -> Vec<String> {
    let mut details = Vec::new();
    if disable_shaderpack {
        let opti_shaders = game_dir.join("optionsshaders.txt");
        if opti_shaders.is_file()
            && let Ok(text) = fs::read_to_string(&opti_shaders)
        {
            let mut replaced = false;
            let mut lines: Vec<String> = text
                .lines()
                .map(|l| {
                    if l.starts_with("shaderPack=") {
                        replaced = true;
                        "shaderPack=OFF".to_string()
                    } else {
                        l.to_string()
                    }
                })
                .collect();
            if !replaced {
                lines.push("shaderPack=OFF".to_string());
            }
            if fs::write(&opti_shaders, format!("{}\n", lines.join("\n"))).is_ok() {
                details.push("已在 optionsshaders.txt 软关闭光影 (shaderPack=OFF)".to_string());
            }
        }
        let iris_props = game_dir.join("config").join("iris.properties");
        if iris_props.is_file()
            && let Ok(text) = fs::read_to_string(&iris_props)
        {
            let mut replaced = false;
            let mut lines: Vec<String> = text
                .lines()
                .map(|l| {
                    if l.starts_with("enableShaders=") {
                        replaced = true;
                        "enableShaders=false".to_string()
                    } else {
                        l.to_string()
                    }
                })
                .collect();
            if !replaced {
                lines.push("enableShaders=false".to_string());
            }
            if fs::write(&iris_props, format!("{}\n", lines.join("\n"))).is_ok() {
                details.push("已在 config/iris.properties 软关闭 Iris/Oculus 光影".to_string());
            }
        }
    }
    if clear_resourcepacks {
        let opts = game_dir.join("options.txt");
        if opts.is_file()
            && let Ok(text) = fs::read_to_string(&opts)
        {
            let ts = unix_timestamp_ms() / 1000;
            let _ = fs::copy(&opts, game_dir.join(format!("options.txt.bak.{ts}")));
            let lines: Vec<String> = text
                .lines()
                .map(|l| {
                    if l.starts_with("resourcePacks:") {
                        "resourcePacks:[\"vanilla\"]".to_string()
                    } else {
                        l.to_string()
                    }
                })
                .collect();
            if fs::write(&opts, format!("{}\n", lines.join("\n"))).is_ok() {
                details.push("已在 options.txt 退回原版默认材质（保留材质包原文件）".to_string());
            }
        }
    }
    details
}
