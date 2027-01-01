use std::path::Path;
use std::sync::Arc;

use core_java::scan_java_runtimes;
use core_launcher::{
    InputGuardStatusDto, get_input_guard_status, quote_windows_argv,
    set_five_shift_sticky_keys_hotkey,
};
use core_net::{MirrorPreference, PoolHealthSnapshot, is_safe_public_https_url};
use core_types::{
    AppError, CredentialStatusSummary, EnvironmentSafetyReport, LaunchStorageMode, UiErrorPayload,
    atomic_write_json,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use crate::commands::instances::open_directory_in_shell;
use crate::state::{AppState, PendingCliActionDto};

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SystemDiagnosticsDto {
    pub app_version: String,
    pub storage_mode: LaunchStorageMode,
    pub exe_dir: String,
    pub data_dir: String,
    pub db_file: String,
    pub logs_dir: String,
    pub db_journal_mode: String,
    pub db_foreign_keys: bool,
    pub db_table_count: u32,
    pub recovered_interrupted_jobs: u32,
    pub single_instance_fingerprint: String,
    pub safety_report: EnvironmentSafetyReport,
    pub credential_status: CredentialStatusSummary,
    pub geek_mode: bool,
    pub reduced_motion: bool,
    pub mirror_preference: MirrorPreference,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResultDto {
    pub current_version: String,
    pub configured: bool,
    pub update_available: bool,
    pub latest_version: Option<String>,
    pub notes: String,
}

pub(crate) async fn get_system_diagnostics_inner(
    state: &AppState,
) -> Result<SystemDiagnosticsDto, UiErrorPayload> {
    let (health_res, geek_res) = tokio::join!(
        state.db.health_check(),
        state.db.get_setting::<bool>("ui.geek_mode"),
    );
    let health = health_res.map_err(UiErrorPayload::from)?;
    let geek_mode = geek_res.map_err(UiErrorPayload::from)?.unwrap_or(false);

    let credential_status = state.secrets.read().status_summary();

    Ok(SystemDiagnosticsDto {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        storage_mode: state.paths.mode,
        exe_dir: state.paths.exe_dir.display().to_string(),
        data_dir: state.paths.canonical_data_dir.display().to_string(),
        db_file: state.paths.db_file.display().to_string(),
        logs_dir: state.paths.logs_dir.display().to_string(),
        db_journal_mode: health.journal_mode,
        db_foreign_keys: health.foreign_keys_enabled,
        db_table_count: health.table_count,
        recovered_interrupted_jobs: health.recovered_interrupted_jobs,
        single_instance_fingerprint: state.single_instance_fingerprint.clone(),
        safety_report: state.safety_report.clone(),
        credential_status,
        geek_mode,
        reduced_motion: state.bootstrap_config.read().ui_performance.reduced_motion,
        mirror_preference: state.net.mirror_preference(),
    })
}

#[tauri::command]
pub async fn get_system_diagnostics(
    state: State<'_, Arc<AppState>>,
) -> Result<SystemDiagnosticsDto, UiErrorPayload> {
    get_system_diagnostics_inner(&state).await
}

#[tauri::command]
pub async fn set_ui_preferences(
    state: State<'_, Arc<AppState>>,
    geek_mode: bool,
    reduced_motion: bool,
) -> Result<(), UiErrorPayload> {
    state
        .db
        .set_setting("ui.geek_mode", &geek_mode)
        .await
        .map_err(UiErrorPayload::from)?;

    let cfg = {
        let mut guard = state.bootstrap_config.write();
        guard.ui_performance.reduced_motion = reduced_motion;
        guard.clone()
    };
    let bootstrap_file = state.paths.bootstrap_file.clone();
    tokio::task::spawn_blocking(move || atomic_write_json(&bootstrap_file, &cfg))
        .await
        .map_err(|e| {
            UiErrorPayload::from(AppError::Internal(format!("写入界面偏好线程异常: {e}")))
        })?
        .map_err(UiErrorPayload::from)?;
    Ok(())
}

#[tauri::command]
pub async fn set_mirror_preference_cmd(
    state: State<'_, Arc<AppState>>,
    preference: MirrorPreference,
) -> Result<MirrorPreference, UiErrorPayload> {
    state
        .db
        .set_setting("net.mirror_preference", &preference)
        .await
        .map_err(UiErrorPayload::from)?;
    state.net.set_mirror_preference(preference);
    Ok(preference)
}

#[tauri::command]
pub async fn open_app_directory_cmd(
    state: State<'_, Arc<AppState>>,
    kind: String,
    java_executable_path: Option<String>,
) -> Result<String, UiErrorPayload> {
    let target_dir = match kind.trim() {
        "data" => state.paths.canonical_data_dir.clone(),
        "logs" => state.paths.logs_dir.clone(),
        "java" => {
            let wanted = java_executable_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    UiErrorPayload::from(AppError::Validation(
                        "缺少 Java 可执行文件路径".to_string(),
                    ))
                })?;
            let runtimes_dir = state.paths.store_dir.join("runtimes");
            let javas = scan_java_runtimes(&state.db, &runtimes_dir)
                .await
                .map_err(UiErrorPayload::from)?;
            let matched = javas
                .into_iter()
                .find(|rt| {
                    if cfg!(windows) {
                        rt.executable_path.eq_ignore_ascii_case(wanted)
                    } else {
                        rt.executable_path == wanted
                    }
                })
                .ok_or_else(|| {
                    UiErrorPayload::from(AppError::Validation(
                        "安全拦截：该路径不在已识别的本地 Java 列表中".to_string(),
                    ))
                })?;
            let exe_path = Path::new(&matched.executable_path);
            exe_path
                .parent()
                .ok_or_else(|| {
                    UiErrorPayload::from(AppError::Validation("无效的 Java 目录路径".to_string()))
                })?
                .to_path_buf()
        }
        other => {
            return Err(UiErrorPayload::from(AppError::Validation(format!(
                "安全拦截：不允许打开未知类型目录 “{other}”"
            ))));
        }
    };

    tokio::task::spawn_blocking(move || open_directory_in_shell(&target_dir))
        .await
        .map_err(|e| UiErrorPayload::from(AppError::Internal(format!("打开目录线程异常: {e}"))))?
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn get_network_pool_health(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<PoolHealthSnapshot>, UiErrorPayload> {
    Ok(state.net.pool_health_snapshots())
}

#[tauri::command]
pub async fn check_app_update(
    app: tauri::AppHandle,
) -> Result<UpdateCheckResultDto, UiErrorPayload> {
    use tauri_plugin_updater::UpdaterExt;

    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let pubkey = option_env!("MORPHCRAFT_UPDATER_PUBKEY").unwrap_or("");
    let endpoint_opt = option_env!("MORPHCRAFT_UPDATER_ENDPOINT")
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut builder = app.updater_builder();
    if let Some(ep) = endpoint_opt {
        let parsed = url::Url::parse(ep).map_err(|e| {
            UiErrorPayload::from(AppError::Validation(format!("更新源地址格式无效: {e}")))
        })?;
        builder = builder.endpoints(vec![parsed]).map_err(|e| {
            UiErrorPayload::from(AppError::Internal(format!("配置更新源失败: {e}")))
        })?;
    }

    let updater = match builder.build() {
        Ok(u) => u,
        Err(_) if pubkey.is_empty() || endpoint_opt.is_none() => {
            return Ok(UpdateCheckResultDto {
                current_version,
                configured: false,
                update_available: false,
                latest_version: None,
                notes: "当前为本地构建版本，未配置自动更新源。".to_string(),
            });
        }
        Err(e) => {
            return Err(UiErrorPayload::from(AppError::Internal(format!(
                "初始化更新检查器失败: {e}"
            ))));
        }
    };

    match updater.check().await {
        Ok(Some(update)) => Ok(UpdateCheckResultDto {
            current_version,
            configured: true,
            update_available: true,
            latest_version: Some(update.version.clone()),
            notes: update
                .body
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("发现新版本 v{}，可前往发布页更新。", update.version)),
        }),
        Ok(None) => Ok(UpdateCheckResultDto {
            current_version: current_version.clone(),
            configured: true,
            update_available: false,
            latest_version: Some(current_version),
            notes: "当前已是最新版本。".to_string(),
        }),
        Err(_) if pubkey.is_empty() || endpoint_opt.is_none() => Ok(UpdateCheckResultDto {
            current_version,
            configured: false,
            update_available: false,
            latest_version: None,
            notes: "当前为本地构建版本，未配置自动更新源。".to_string(),
        }),
        Err(e) => Err(UiErrorPayload::from(AppError::Network {
            context: "检查应用更新失败".to_string(),
            detail: e.to_string(),
        })),
    }
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), UiErrorPayload> {
    let trimmed = url.trim();
    if trimmed.chars().any(char::is_control) || !is_safe_public_https_url(trimmed) {
        return Err(UiErrorPayload::from(AppError::Validation(
            "安全拦截：仅允许通过系统默认浏览器打开合法公网 HTTPS 链接。".to_string(),
        )));
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|e| UiErrorPayload::from(AppError::Validation(format!("无效的外部链接: {e}"))))?;

    let safe_url = parsed.as_str().to_string();
    tokio::task::spawn_blocking(move || -> Result<(), AppError> {
        #[cfg(target_os = "windows")]
        {
            use std::ffi::OsStr;
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::UI::Shell::ShellExecuteW;
            use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

            let verb: Vec<u16> = "open\0".encode_utf16().collect();
            let target: Vec<u16> = OsStr::new(&safe_url)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let code = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    verb.as_ptr(),
                    target.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                )
            } as isize;
            if code <= 32 {
                return Err(AppError::Internal(format!(
                    "调用系统默认浏览器失败 (ShellExecuteW code {code})"
                )));
            }
        }
        #[cfg(target_os = "macos")]
        {
            let mut child = std::process::Command::new("open")
                .arg(&safe_url)
                .spawn()
                .map_err(|e| AppError::io("调用系统默认浏览器", e))?;
            let _ = std::thread::Builder::new()
                .name("reap-open-url".to_string())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let mut child = std::process::Command::new("xdg-open")
                .arg(&safe_url)
                .spawn()
                .map_err(|e| AppError::io("调用系统默认浏览器", e))?;
            let _ = std::thread::Builder::new()
                .name("reap-xdg-open-url".to_string())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
        Ok(())
    })
    .await
    .map_err(|e| UiErrorPayload::from(AppError::Internal(format!("打开外部链接线程异常: {e}"))))?
    .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn get_input_guard_status_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: Option<String>,
) -> Result<InputGuardStatusDto, UiErrorPayload> {
    Ok(get_input_guard_status(&state.db, instance_id.as_deref()).await)
}

#[tauri::command]
pub async fn set_sticky_keys_hotkey_cmd(enabled: bool) -> Result<bool, UiErrorPayload> {
    tokio::task::spawn_blocking(move || set_five_shift_sticky_keys_hotkey(enabled))
        .await
        .map_err(|e| {
            UiErrorPayload::from(AppError::Internal(format!("修改粘滞键热键线程异常: {e}")))
        })
}

#[tauri::command]
pub async fn get_cli_launch_command_preview_cmd(
    instance_id: String,
    server: Option<String>,
    world: Option<String>,
    show_window: bool,
) -> Result<String, UiErrorPayload> {
    let exe = std::env::current_exe()
        .map(|p| dunce::simplified(&p).to_string_lossy().into_owned())
        .unwrap_or_else(|_| "morphcraft.exe".to_string());
    let mut args = vec!["--launch".to_string(), instance_id];
    if let Some(s) = server.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--server".to_string());
        args.push(s.to_string());
    }
    if let Some(w) = world.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--world".to_string());
        args.push(w.to_string());
    }
    if show_window {
        args.push("--show-window".to_string());
    }
    Ok(format!(
        "{} {}",
        quote_windows_argv(&[exe]),
        quote_windows_argv(&args)
    ))
}

#[tauri::command]
pub async fn take_pending_cli_action_cmd(
    state: State<'_, Arc<AppState>>,
) -> Result<Option<PendingCliActionDto>, UiErrorPayload> {
    Ok(state.pending_cli_action.lock().take())
}
