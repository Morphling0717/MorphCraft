//! Zero-admin `EasyTier (no-tun)` P2P multiplayer, cross-launcher `Scaffolding-MC` rooms,
//! and 5-gate zero-trust room environment sync Tauri IPC commands.

use std::path::PathBuf;
use std::sync::Arc;
#[cfg(target_os = "windows")]
use std::sync::OnceLock;

use core_launcher::{LaunchTargetOverride, RunningInstanceInfo};
use core_p2p::{
    CreateHostRoomReq, ExecuteP2pSyncReq, P2pNodeEndpointDto, P2pRoomRole, P2pRoomStateDto,
    P2pRuntimeStatusDto, P2pSettingsDto, P2pSyncPreviewDto, P2pSyncResultDto,
    collect_bootstrap_nodes, get_p2p_settings, import_local_easytier_archive, parse_room_code,
    save_p2p_settings,
};
use core_types::{AppError, TaskKind, UiErrorPayload};
#[cfg(target_os = "windows")]
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;
use tauri::ipc::Channel;

use crate::commands::launch::launch_instance_inner;
use crate::state::{AppState, cancel_stream_subscription_if_matches, replace_stream_subscription};

fn current_cf_api_key(state: &AppState) -> Option<String> {
    state
        .secrets
        .read()
        .curseforge_api_key()
        .map(ToString::to_string)
}

async fn resolve_default_player_name(state: &AppState) -> Option<String> {
    let accounts = state.db.list_accounts().await.ok()?;
    let active = accounts
        .iter()
        .find(|a| a.is_default)
        .or_else(|| accounts.first())?;
    let trimmed = active.username.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

#[tauri::command]
pub async fn get_p2p_runtime_status_cmd(
    state: State<'_, Arc<AppState>>,
) -> Result<P2pRuntimeStatusDto, UiErrorPayload> {
    state
        .p2p
        .get_runtime_status(&state.db)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn prepare_p2p_runtime_cmd(
    state: State<'_, Arc<AppState>>,
) -> Result<P2pRuntimeStatusDto, UiErrorPayload> {
    let status = state
        .p2p
        .get_runtime_status(&state.db)
        .await
        .map_err(UiErrorPayload::from)?;
    if status.ready {
        return Ok(status);
    }

    let task_node = state.tasks.create_task(
        "下载联机组件 (EasyTier)",
        TaskKind::P2pSync,
        1,
        status.expected_size_bytes.get(),
    );
    let res = state
        .p2p
        .prepare_runtime(&state.db, &state.net, Some(&task_node))
        .await;
    match &res {
        Ok(_) => task_node.mark_completed("联机组件已准备就绪"),
        Err(AppError::Canceled) => task_node.mark_canceled("已取消下载联机组件"),
        Err(err) => task_node.mark_failed(err.to_string()),
    }
    res.map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn import_local_p2p_runtime_cmd(
    state: State<'_, Arc<AppState>>,
    archive_path: String,
) -> Result<P2pRuntimeStatusDto, UiErrorPayload> {
    let p = PathBuf::from(archive_path.trim());
    import_local_easytier_archive(&state.db, &state.paths, &p)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn get_p2p_nodes_status_cmd(
    state: State<'_, Arc<AppState>>,
    probe_rtt: bool,
) -> Result<Vec<P2pNodeEndpointDto>, UiErrorPayload> {
    Ok(collect_bootstrap_nodes(&state.db, &state.net, probe_rtt).await)
}

#[tauri::command]
pub async fn get_p2p_settings_cmd(
    state: State<'_, Arc<AppState>>,
) -> Result<P2pSettingsDto, UiErrorPayload> {
    get_p2p_settings(&state.db)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn set_p2p_custom_nodes_cmd(
    state: State<'_, Arc<AppState>>,
    custom_urls: Vec<String>,
    custom_easytier_path: Option<String>,
) -> Result<P2pSettingsDto, UiErrorPayload> {
    save_p2p_settings(&state.db, custom_urls, custom_easytier_path)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn create_p2p_host_room_cmd(
    state: State<'_, Arc<AppState>>,
    mut req: CreateHostRoomReq,
) -> Result<P2pRoomStateDto, UiErrorPayload> {
    if req
        .host_display_name
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        req.host_display_name = resolve_default_player_name(&state).await;
    }

    let rt_status = state
        .p2p
        .get_runtime_status(&state.db)
        .await
        .map_err(UiErrorPayload::from)?;
    let prepare_task = (!rt_status.ready).then(|| {
        state.tasks.create_task(
            "下载联机组件 (EasyTier)",
            TaskKind::P2pSync,
            1,
            rt_status.expected_size_bytes.get(),
        )
    });

    let res = state
        .p2p
        .create_host_room(&state.db, &state.net, req, prepare_task.as_deref())
        .await;
    if let Some(ref task) = prepare_task {
        match &res {
            Ok(_) => task.mark_completed("联机组件已就绪并成功创建房间"),
            Err(AppError::Canceled) => task.mark_canceled("已取消创建房间"),
            Err(err) => task.mark_failed(err.to_string()),
        }
    }
    res.map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn set_p2p_host_manual_port_cmd(
    state: State<'_, Arc<AppState>>,
    port: Option<u16>,
) -> Result<P2pRoomStateDto, UiErrorPayload> {
    state
        .p2p
        .set_host_manual_port(port)
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn join_p2p_room_cmd(
    state: State<'_, Arc<AppState>>,
    room_code: String,
) -> Result<P2pRoomStateDto, UiErrorPayload> {
    let guest_name = resolve_default_player_name(&state).await;
    let rt_status = state
        .p2p
        .get_runtime_status(&state.db)
        .await
        .map_err(UiErrorPayload::from)?;
    let prepare_task = (!rt_status.ready).then(|| {
        state.tasks.create_task(
            "下载联机组件 (EasyTier)",
            TaskKind::P2pSync,
            1,
            rt_status.expected_size_bytes.get(),
        )
    });

    let res = state
        .p2p
        .join_guest_room(
            &state.db,
            &state.net,
            &room_code,
            guest_name,
            prepare_task.as_deref(),
        )
        .await;
    if let Some(ref task) = prepare_task {
        match &res {
            Ok(_) => task.mark_completed("联机组件已就绪，正在加入房间"),
            Err(AppError::Canceled) => task.mark_canceled("已取消加入房间"),
            Err(err) => task.mark_failed(err.to_string()),
        }
    }
    res.map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn leave_p2p_room_cmd(state: State<'_, Arc<AppState>>) -> Result<(), UiErrorPayload> {
    state.p2p.leave_room().await;
    Ok(())
}

#[tauri::command]
pub async fn get_p2p_room_state_cmd(
    state: State<'_, Arc<AppState>>,
) -> Result<P2pRoomStateDto, UiErrorPayload> {
    Ok(state.p2p.get_state())
}

#[tauri::command]
pub async fn subscribe_p2p_room_state_cmd(
    state: State<'_, Arc<AppState>>,
    subscription_id: String,
    channel: Channel<P2pRoomStateDto>,
) -> Result<(), UiErrorPayload> {
    let next_token = replace_stream_subscription(&state.p2p_sampler_token, subscription_id);

    let mut rx = state.p2p.subscribe();
    let initial = rx.borrow_and_update().clone();
    let _ = channel.send(initial);

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = next_token.cancelled() => break,
                changed = rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    let snapshot = rx.borrow_and_update().clone();
                    if channel.send(snapshot).is_err() {
                        break;
                    }
                }
            }
        }
    });

    Ok(())
}

#[tauri::command]
pub async fn unsubscribe_p2p_room_state_cmd(
    state: State<'_, Arc<AppState>>,
    subscription_id: String,
) -> Result<(), UiErrorPayload> {
    cancel_stream_subscription_if_matches(&state.p2p_sampler_token, &subscription_id);
    Ok(())
}

#[tauri::command]
pub async fn preview_p2p_environment_sync_cmd(
    state: State<'_, Arc<AppState>>,
    target_instance_id: Option<String>,
) -> Result<P2pSyncPreviewDto, UiErrorPayload> {
    let cf_key = current_cf_api_key(&state);
    state
        .p2p
        .preview_environment_sync(&state.db, &state.net, cf_key, target_instance_id.as_deref())
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn execute_p2p_environment_sync_cmd(
    state: State<'_, Arc<AppState>>,
    req: ExecuteP2pSyncReq,
) -> Result<P2pSyncResultDto, UiErrorPayload> {
    let cf_key = current_cf_api_key(&state);
    let task_node = state
        .tasks
        .create_task("同步 Mod 与配置", TaskKind::P2pSync, 3, 0);
    let procs = state.processes.clone();

    let res = state
        .p2p
        .execute_environment_sync(
            &state.db,
            &state.net,
            &state.instance_locks,
            cf_key,
            &req,
            move |inst_id| procs.is_running(inst_id),
            Some(&task_node),
        )
        .await;

    match &res {
        Ok(report) => task_node.mark_completed(format!(
            "同步完成：本地复用 {} 项，镜像下载 {} 项，P2P 同步 {} 项",
            report.cas_reused_files, report.mirror_downloaded_files, report.p2p_transferred_files
        )),
        Err(AppError::Canceled) => task_node.mark_canceled("已取消同步"),
        Err(err) => task_node.mark_failed(err.to_string()),
    }
    res.map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn launch_instance_into_p2p_room_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    account_id: Option<String>,
) -> Result<RunningInstanceInfo, UiErrorPayload> {
    let room = state.p2p.get_state();
    let target_override = match room.role {
        P2pRoomRole::Guest => {
            let local_port = room.guest_local_port.ok_or_else(|| {
                UiErrorPayload::from(AppError::Validation(
                    "房主尚未开放局域网或本地联机通道尚未就绪，请稍候再点进服。".to_string(),
                ))
            })?;
            Some(LaunchTargetOverride {
                server_host: Some("127.0.0.1".to_string()),
                server_port: Some(local_port),
                singleplayer_world: None,
            })
        }
        P2pRoomRole::Host | P2pRoomRole::None => None,
    };

    launch_instance_inner(&state, &instance_id, account_id, target_override)
        .await
        .map_err(UiErrorPayload::from)
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardSniffDto {
    pub supported: bool,
    pub room_code: Option<String>,
}

fn sniff_os_clipboard_room_code_fast() -> ClipboardSniffDto {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, GetClipboardData, GetClipboardSequenceNumber,
            IsClipboardFormatAvailable, OpenClipboard,
        };
        use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

        static LAST_WIN_CLIP_SEQ: OnceLock<Mutex<(u32, Option<String>)>> = OnceLock::new();
        let cache = LAST_WIN_CLIP_SEQ.get_or_init(|| Mutex::new((0, None)));

        const CF_UNICODETEXT: u32 = 13;
        unsafe {
            let seq = GetClipboardSequenceNumber();
            if seq != 0 {
                let guard = cache.lock();
                if guard.0 == seq {
                    return ClipboardSniffDto {
                        supported: true,
                        room_code: guard.1.clone(),
                    };
                }
            }

            if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
                if seq != 0 {
                    *cache.lock() = (seq, None);
                }
                return ClipboardSniffDto {
                    supported: true,
                    room_code: None,
                };
            }
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return ClipboardSniffDto {
                    supported: true,
                    room_code: cache.lock().1.clone(),
                };
            }
            let raw_text = (|| -> Option<String> {
                let handle = GetClipboardData(CF_UNICODETEXT);
                if handle.is_null() {
                    return None;
                }
                let byte_len = GlobalSize(handle);
                if byte_len < 2 {
                    return None;
                }
                let ptr = GlobalLock(handle) as *const u16;
                if ptr.is_null() {
                    return None;
                }
                let max_units = (byte_len / 2).min(4096);
                let slice = std::slice::from_raw_parts(ptr, max_units);
                let nul_pos = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                let decoded = String::from_utf16_lossy(&slice[..nul_pos]);
                let _ = GlobalUnlock(handle);
                Some(decoded)
            })();
            let _ = CloseClipboard();

            let parsed_code = raw_text
                .as_deref()
                .and_then(|raw| parse_room_code(raw).ok().map(|p| p.canonical));
            if seq != 0 {
                *cache.lock() = (seq, parsed_code.clone());
            }
            ClipboardSniffDto {
                supported: true,
                room_code: parsed_code,
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        use std::io::Read;
        use std::process::{Command, Stdio};

        let Ok(mut child) = Command::new("pbpaste")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return ClipboardSniffDto {
                supported: false,
                room_code: None,
            };
        };
        let mut buf = Vec::with_capacity(1024);
        if let Some(mut stdout) = child.stdout.take() {
            let _ = stdout.by_ref().take(8192).read_to_end(&mut buf);
        }
        let _ = child.kill();
        let _ = child.wait();
        let text = String::from_utf8_lossy(&buf);
        let code = parse_room_code(&text).ok().map(|p| p.canonical);
        ClipboardSniffDto {
            supported: true,
            room_code: code,
        }
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        ClipboardSniffDto {
            supported: false,
            room_code: None,
        }
    }
}

/// Privacy-preserving OS clipboard room-code detector:
/// - Returns `supported: true` on native OS backends so the WebView NEVER falls back to
///   `navigator.clipboard.readText()` (which would read non-room-code text into JS memory);
/// - Uses Win32 `GetClipboardSequenceNumber()` to skip `OpenClipboard()` completely when unchanged;
/// - Emits ONLY a validated canonical `U/NNNN-NNNN-SSSS-SSSS` Base34 mod-7 room code or `None`.
#[tauri::command]
pub async fn sniff_clipboard_p2p_room_code_cmd() -> ClipboardSniffDto {
    tokio::task::spawn_blocking(sniff_os_clipboard_room_code_fast)
        .await
        .unwrap_or(ClipboardSniffDto {
            supported: false,
            room_code: None,
        })
}
