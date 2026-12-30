use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use core_launcher::resolve_game_dir;
use core_types::{AppError, SafeJsUint, UiErrorPayload};
use tauri::State;

use crate::state::AppState;
use crate::visual_assets::bootstrap::{
    VisualBootstrapStatusDto, check_visual_bootstrap_status, run_visual_bootstrap,
};
use crate::visual_assets::media_protocol::is_safe_single_segment;
use crate::visual_assets::skin_avatar::{
    resolve_active_or_default_skin, set_account_custom_local_skin,
};
use crate::visual_assets::{
    AccountSkinAvatarDto, InstanceVisualMediaDto, McNativeTexturePackDto, WorldSavePreviewDto,
    load_or_extract_mc_textures,
};

fn is_supported_screenshot_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp"))
        && is_safe_single_segment(name)
}

fn scan_instance_disk_media(
    instance_id: &str,
    game_dir: &Path,
    mod_icon_keys: Vec<String>,
    mod_count: u64,
) -> InstanceVisualMediaDto {
    // 1. Scan `screenshots/` sorted newest-first
    let shots_dir = game_dir.join("screenshots");
    let mut shots: Vec<(u64, String)> = Vec::new();
    if let Ok(entries) = fs::read_dir(&shots_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if !path.is_file() || !is_supported_screenshot_name(&name) {
                continue;
            }
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            shots.push((mtime, name));
        }
    }
    shots.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let screenshot_count = shots.len() as u64;
    let recent_screenshot_keys: Vec<String> = shots
        .into_iter()
        .take(3)
        .map(|(_, file_name)| format!("screenshot/{instance_id}/{file_name}"))
        .collect();
    let hero_screenshot_key = recent_screenshot_keys.first().cloned();

    // 2. Scan `saves/` world folders + `icon.png`
    let saves_dir = game_dir.join("saves");
    let mut worlds: Vec<(u64, String, bool)> = Vec::new();
    if let Ok(entries) = fs::read_dir(&saves_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let folder_name = entry.file_name().to_string_lossy().to_string();
            if !path.is_dir() || !is_safe_single_segment(&folder_name) {
                continue;
            }
            if !path.join("level.dat").is_file() && !path.join("level.dat_old").is_file() {
                continue;
            }
            let has_icon = path.join("icon.png").is_file();
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            worlds.push((mtime, folder_name, has_icon));
        }
    }
    worlds.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let world_count = worlds.len() as u64;
    let world_saves: Vec<WorldSavePreviewDto> = worlds
        .into_iter()
        .take(4)
        .map(|(_, folder_name, has_icon)| WorldSavePreviewDto {
            icon_media_key: if has_icon {
                Some(format!("save-icon/{instance_id}/{folder_name}"))
            } else {
                None
            },
            folder_name,
        })
        .collect();

    InstanceVisualMediaDto {
        instance_id: instance_id.to_string(),
        hero_screenshot_key,
        recent_screenshot_keys,
        screenshot_count: SafeJsUint::new_saturating(screenshot_count),
        world_saves,
        world_count: SafeJsUint::new_saturating(world_count),
        mod_icon_keys,
        mod_count: SafeJsUint::new_saturating(mod_count),
    }
}

#[tauri::command]
pub async fn get_mc_native_textures_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: Option<String>,
) -> Result<McNativeTexturePackDto, UiErrorPayload> {
    let (inst_dir, mc_ver): (Option<PathBuf>, Option<String>) = if let Some(ref id) = instance_id {
        if let Some(inst) = state
            .db
            .get_instance(id)
            .await
            .map_err(UiErrorPayload::from)?
        {
            let dir = resolve_game_dir(&state.paths, &inst);
            state
                .visuals
                .register_instance_game_dir(&inst.id, dir.clone());
            (Some(dir), Some(inst.mc_version))
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let st = state.inner().clone();
    let pack = tokio::task::spawn_blocking(move || {
        load_or_extract_mc_textures(
            &st.paths,
            inst_dir.as_deref(),
            mc_ver.as_deref(),
            &st.visuals,
        )
    })
    .await
    .map_err(|e| {
        UiErrorPayload::from(AppError::Internal(format!("提取原生方块贴图任务失败: {e}")))
    })?;

    Ok((*pack).clone())
}

#[tauri::command]
pub async fn list_instances_visual_media_cmd(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<InstanceVisualMediaDto>, UiErrorPayload> {
    let instances = state
        .db
        .list_instances()
        .await
        .map_err(UiErrorPayload::from)?;

    let icons_root = state.paths.store_dir.join("icons");
    let mut jobs: Vec<(String, PathBuf, Vec<String>, u64)> = Vec::with_capacity(instances.len());

    for inst in instances {
        let game_dir = resolve_game_dir(&state.paths, &inst);
        state
            .visuals
            .register_instance_game_dir(&inst.id, game_dir.clone());

        let joined = state
            .db
            .list_instance_files_with_blobs(&inst.id, Some("mods"))
            .await
            .unwrap_or_default();
        let mod_count = joined.iter().filter(|r| r.file.enabled).count() as u64;
        let mut mod_icon_keys = Vec::new();
        for row in joined {
            if !row.file.enabled {
                continue;
            }
            if let Some(sha1) = row.blob.icon_sha1
                && sha1.len() == 40
                && sha1.chars().all(|c| c.is_ascii_hexdigit())
                && icons_root
                    .join(format!("{}.png", sha1.to_ascii_lowercase()))
                    .is_file()
            {
                let key = format!("cas-icon/{}", sha1.to_ascii_lowercase());
                if !mod_icon_keys.contains(&key) {
                    mod_icon_keys.push(key);
                }
                if mod_icon_keys.len() >= 4 {
                    break;
                }
            }
        }
        jobs.push((inst.id, game_dir, mod_icon_keys, mod_count));
    }

    tokio::task::spawn_blocking(move || {
        jobs.into_iter()
            .map(|(id, dir, icons, count)| scan_instance_disk_media(&id, &dir, icons, count))
            .collect()
    })
    .await
    .map_err(|e| UiErrorPayload::from(AppError::Internal(format!("扫描实例视觉媒体异常: {e}"))))
}

#[tauri::command]
pub async fn get_account_skin_avatar_cmd(
    state: State<'_, Arc<AppState>>,
    account_id: Option<String>,
) -> Result<AccountSkinAvatarDto, UiErrorPayload> {
    let accounts = state
        .db
        .list_accounts()
        .await
        .map_err(UiErrorPayload::from)?;

    let selected = if let Some(ref target_id) = account_id {
        accounts.iter().find(|a| &a.id == target_id)
    } else {
        accounts
            .iter()
            .find(|a| a.is_default)
            .or_else(|| accounts.first())
    };

    Ok(resolve_active_or_default_skin(selected, &state.paths, &state.net).await)
}

#[tauri::command]
pub async fn set_account_local_skin_cmd(
    state: State<'_, Arc<AppState>>,
    account_id: String,
    source_png_path: Option<String>,
    slim_arms: bool,
) -> Result<AccountSkinAvatarDto, UiErrorPayload> {
    let accounts = state
        .db
        .list_accounts()
        .await
        .map_err(UiErrorPayload::from)?;
    let account = accounts
        .into_iter()
        .find(|a| a.id == account_id)
        .ok_or_else(|| {
            UiErrorPayload::from(AppError::Validation(format!("未找到账号: {account_id}")))
        })?;

    let src_buf = source_png_path.map(PathBuf::from);
    set_account_custom_local_skin(&account, &state.paths, src_buf.as_deref(), slim_arms)
        .map_err(UiErrorPayload::from)?;

    Ok(resolve_active_or_default_skin(Some(&account), &state.paths, &state.net).await)
}

#[tauri::command]
pub async fn get_visual_bootstrap_status_cmd(
    state: State<'_, Arc<AppState>>,
) -> Result<VisualBootstrapStatusDto, UiErrorPayload> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || check_visual_bootstrap_status(&paths))
        .await
        .map_err(|e| {
            UiErrorPayload::from(AppError::Internal(format!(
                "检查官方基础材质缓存状态失败: {e}"
            )))
        })
}

#[tauri::command]
pub async fn run_visual_bootstrap_cmd(
    state: State<'_, Arc<AppState>>,
) -> Result<VisualBootstrapStatusDto, UiErrorPayload> {
    run_visual_bootstrap(&state.paths, &state.net, &state.tasks, &state.visuals)
        .await
        .map_err(UiErrorPayload::from)
}
