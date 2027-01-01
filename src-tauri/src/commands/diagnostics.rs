use std::sync::Arc;

use core_launcher::{
    CrashAnalyzerEngine, CrashDiagnosisReport, DiagnosticExportDto, DualZoneProcessBuffer,
    FixAction, FixExecutionResultDto, GameLogLine, HistoricalLogFileDto, LogLevel, LogStreamKind,
    MclogsUploadResultDto, RedactionContext, RedactionPreviewDto, classify_log_level,
    collect_forensic_bundle, execute_fix_action_with_context, export_diagnostic_bundle_zip,
    list_instance_log_files, read_instance_historical_log, redact_log_five_layers,
    resolve_game_dir, truncate_log_for_mclogs, upload_to_mclogs,
};
use core_types::{AppError, AppResult, SafeJsUint, UiErrorPayload, unix_timestamp_ms};
use tauri::State;
use tauri::ipc::Channel;
use tracing::{debug, warn};

use crate::commands::launch::launch_instance_inner;
use crate::state::{AppState, cancel_stream_subscription_if_matches, replace_stream_subscription};

/// Subscribes to real-time crash diagnosis reports across all instances.
/// Immediately replays any existing cached crash reports (critical for Headless CLI -> GUI wakeups!).
#[tauri::command]
pub async fn subscribe_crash_reports_cmd(
    state: State<'_, Arc<AppState>>,
    subscription_id: String,
    channel: Channel<CrashDiagnosisReport>,
) -> Result<(), UiErrorPayload> {
    let next_token = replace_stream_subscription(&state.crash_sampler_token, subscription_id);

    for cached in state.processes.all_latest_crash_reports() {
        let _ = channel.send(cached);
    }

    let mut rx = state.processes.subscribe_crash_reports();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                () = next_token.cancelled() => {
                    debug!("Crash report sampler superseded by newer subscription");
                    break;
                }
                recv = rx.recv() => {
                    match recv {
                        Ok(report) => {
                            if channel.send(report).is_err() {
                                debug!("Crash report IPC channel closed by frontend");
                                break;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    Ok(())
}

#[tauri::command]
pub async fn unsubscribe_crash_reports_cmd(
    state: State<'_, Arc<AppState>>,
    subscription_id: String,
) -> Result<(), UiErrorPayload> {
    cancel_stream_subscription_if_matches(&state.crash_sampler_token, &subscription_id);
    Ok(())
}

#[tauri::command]
pub async fn dismiss_instance_crash_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<(), UiErrorPayload> {
    state.processes.dismiss_crash_report(&instance_id);
    Ok(())
}

#[tauri::command]
pub async fn get_latest_crash_report_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<Option<CrashDiagnosisReport>, UiErrorPayload> {
    Ok(state.processes.latest_crash_report(&instance_id))
}

#[tauri::command]
pub async fn diagnose_instance_logs_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<CrashDiagnosisReport, UiErrorPayload> {
    let inst = state
        .db
        .get_instance(&instance_id)
        .await
        .map_err(UiErrorPayload::from)?
        .ok_or_else(|| {
            UiErrorPayload::from(AppError::Validation(format!("找不到实例: {instance_id}")))
        })?;
    let game_dir = resolve_game_dir(&state.paths, &inst);
    let recent_lines: Vec<String> = state
        .processes
        .recent_logs(&instance_id)
        .into_iter()
        .map(|l| l.text)
        .collect();

    let gdir_clone = game_dir.clone();
    let bundle = tokio::task::spawn_blocking(move || {
        let mut live_buf = DualZoneProcessBuffer::new();
        for line in recent_lines {
            live_buf.push_line(line);
        }
        collect_forensic_bundle(&gdir_clone, 1, 0, None, Some(&live_buf))
    })
    .await
    .map_err(|e| UiErrorPayload::from(AppError::Internal(format!("崩溃分析异常: {e}"))))?;

    let current_xmx = inst.jvm_max_mb.map(|v| v.clamp(256, 65_536) as u32);
    let report = CrashAnalyzerEngine::diagnose(
        &state.db,
        &inst,
        &game_dir,
        inst.java_override_path.as_deref(),
        current_xmx,
        &bundle,
    )
    .await;
    state.processes.record_crash_report(report.clone());
    Ok(report)
}

#[tauri::command]
pub async fn execute_crash_fix_action_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    action: FixAction,
) -> Result<FixExecutionResultDto, UiErrorPayload> {
    if state.processes.is_running(&instance_id) {
        return Err(UiErrorPayload::from(AppError::InstanceBusy {
            instance_id,
            reason: "游戏仍在运行中，请先停止游戏再执行自动修复".to_string(),
        }));
    }

    let ms_cid = state.secrets.read().ms_client_id().map(ToString::to_string);
    let cf_key = state
        .secrets
        .read()
        .curseforge_api_key()
        .map(ToString::to_string);

    let last_launch_ctx = state.processes.last_launch_context(&instance_id);
    let last_acc_id = last_launch_ctx.as_ref().map(|(aid, _)| aid.as_str());

    let mut res = execute_fix_action_with_context(
        &state.db,
        &state.net,
        &state.paths,
        &state.tasks,
        &state.instance_locks,
        &state.blocked_downloads,
        &state.vault,
        &state.claims,
        ms_cid.as_deref(),
        cf_key,
        &instance_id,
        last_acc_id,
        action,
    )
    .await
    .map_err(UiErrorPayload::from)?;

    let _ = state.db.clear_instance_abnormal_flag(&instance_id).await;

    if res.should_relaunch {
        let (relaunch_acc, relaunch_target) = match last_launch_ctx {
            Some((aid, target)) => (Some(aid), target),
            None => (None, None),
        };
        match launch_instance_inner(state.inner(), &instance_id, relaunch_acc, relaunch_target)
            .await
        {
            Ok(run_info) => {
                state.processes.dismiss_crash_report(&instance_id);
                res.details
                    .push(format!("已自动重启游戏实例 (PID {})", run_info.pid));
            }
            Err(err) => {
                warn!(error = %err, "Auto-relaunch after crash fix failed");
                res.should_relaunch = false;
                res.details
                    .push(format!("修复已生效，但自动重启失败: {err}"));
            }
        }
    }

    Ok(res)
}

#[tauri::command]
pub async fn list_instance_log_files_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<Vec<HistoricalLogFileDto>, UiErrorPayload> {
    let inst = state
        .db
        .get_instance(&instance_id)
        .await
        .map_err(UiErrorPayload::from)?
        .ok_or_else(|| {
            UiErrorPayload::from(AppError::Validation(format!("找不到实例: {instance_id}")))
        })?;
    let game_dir = resolve_game_dir(&state.paths, &inst);
    let items = tokio::task::spawn_blocking(move || list_instance_log_files(&game_dir))
        .await
        .map_err(|e| UiErrorPayload::from(AppError::Internal(format!("枚举日志目录异常: {e}"))))?;
    Ok(items)
}

#[tauri::command]
pub async fn read_instance_historical_log_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    relative_path: String,
) -> Result<String, UiErrorPayload> {
    let inst = state
        .db
        .get_instance(&instance_id)
        .await
        .map_err(UiErrorPayload::from)?
        .ok_or_else(|| {
            UiErrorPayload::from(AppError::Validation(format!("找不到实例: {instance_id}")))
        })?;
    let game_dir = resolve_game_dir(&state.paths, &inst);
    tokio::task::spawn_blocking(move || read_instance_historical_log(&game_dir, &relative_path))
        .await
        .map_err(|e| UiErrorPayload::from(AppError::Internal(format!("读取历史日志异常: {e}"))))?
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn tail_instance_latest_log_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    max_lines: Option<u32>,
) -> Result<Vec<GameLogLine>, UiErrorPayload> {
    let inst = state
        .db
        .get_instance(&instance_id)
        .await
        .map_err(UiErrorPayload::from)?
        .ok_or_else(|| {
            UiErrorPayload::from(AppError::Validation(format!("找不到实例: {instance_id}")))
        })?;
    let game_dir = resolve_game_dir(&state.paths, &inst);
    let ctx = build_redaction_context(state.inner(), &instance_id, false);
    let cap = max_lines.unwrap_or(1500).clamp(50, 5000) as usize;

    tokio::task::spawn_blocking(move || {
        let raw = read_instance_historical_log(&game_dir, "logs/latest.log").unwrap_or_else(|_| {
            let files = list_instance_log_files(&game_dir);
            files
                .first()
                .and_then(|f| read_instance_historical_log(&game_dir, &f.relative_path).ok())
                .unwrap_or_default()
        });
        if raw.trim().is_empty() {
            return Vec::new();
        }
        let all_lines: Vec<&str> = raw.lines().collect();
        let start = all_lines.len().saturating_sub(cap);
        let tail_joined = all_lines[start..].join("\n");
        let redacted = redact_log_five_layers(&tail_joined, &ctx);
        let now_ms = SafeJsUint::new_saturating(unix_timestamp_ms());
        let mut prev_level = LogLevel::Info;
        redacted
            .sanitized_text
            .lines()
            .enumerate()
            .map(|(idx, line)| {
                let level = classify_log_level(line, LogStreamKind::Stdout, prev_level);
                prev_level = level;
                GameLogLine {
                    seq_id: SafeJsUint::new_saturating((idx + 1) as u64),
                    timestamp_ms: now_ms,
                    stream: LogStreamKind::Stdout,
                    level,
                    text: line.to_string(),
                }
            })
            .collect()
    })
    .await
    .map_err(|e| UiErrorPayload::from(AppError::Internal(format!("读取最新历史日志尾行异常: {e}"))))
}

async fn gather_log_text_for_export(
    state: &Arc<AppState>,
    instance_id: &str,
    relative_path: Option<&str>,
) -> AppResult<String> {
    let inst = state
        .db
        .get_instance(instance_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("找不到实例: {instance_id}")))?;
    let game_dir = resolve_game_dir(&state.paths, &inst);

    if let Some(rel) = relative_path.map(str::trim).filter(|s| !s.is_empty()) {
        let rel_owned = rel.to_string();
        return tokio::task::spawn_blocking(move || {
            read_instance_historical_log(&game_dir, &rel_owned)
        })
        .await
        .map_err(|e| AppError::Internal(format!("读取目标日志异常: {e}")))?;
    }

    let lines = state.processes.recent_logs(instance_id);
    if !lines.is_empty() {
        return Ok(lines
            .into_iter()
            .map(|l| l.text)
            .collect::<Vec<_>>()
            .join("\n"));
    }

    tokio::task::spawn_blocking(move || {
        read_instance_historical_log(&game_dir, "logs/latest.log").or_else(|_| {
            let files = list_instance_log_files(&game_dir);
            if let Some(first) = files.first() {
                read_instance_historical_log(&game_dir, &first.relative_path)
            } else {
                Ok(String::new())
            }
        })
    })
    .await
    .map_err(|e| AppError::Internal(format!("读取最新日志异常: {e}")))?
}

fn build_redaction_context(
    state: &Arc<AppState>,
    instance_id: &str,
    keep_server_ips: bool,
) -> RedactionContext {
    let mut active_tokens = state.processes.active_secret_tokens(instance_id);
    if let Some(cf_key) = state.secrets.read().curseforge_api_key() {
        active_tokens.push(cf_key.to_string());
    }
    let mut ctx = RedactionContext::from_host_env(active_tokens);
    ctx.keep_server_ips = keep_server_ips;
    ctx
}

#[tauri::command]
pub async fn preview_redacted_log_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    relative_path: Option<String>,
    keep_server_ips: bool,
) -> Result<RedactionPreviewDto, UiErrorPayload> {
    let raw = gather_log_text_for_export(state.inner(), &instance_id, relative_path.as_deref())
        .await
        .map_err(UiErrorPayload::from)?;
    let ctx = build_redaction_context(state.inner(), &instance_id, keep_server_ips);
    let preview = tokio::task::spawn_blocking(move || {
        let original_lines = raw.lines().count() as u32;
        let original_bytes = SafeJsUint::new_saturating(raw.len() as u64);
        let red = redact_log_five_layers(&raw, &ctx);
        let (truncated_text, truncated) = truncate_log_for_mclogs(&red.sanitized_text);
        let preview_text = if truncated_text.len() > 120 * 1024 {
            let mut cut = 120 * 1024;
            while cut > 0 && !truncated_text.is_char_boundary(cut) {
                cut -= 1;
            }
            format!(
                "{}\n\n... [预览已截断前 120 KiB，上传时将提交完整脱敏日志]",
                &truncated_text[..cut]
            )
        } else {
            truncated_text
        };
        RedactionPreviewDto {
            sanitized_text: preview_text,
            summary: red.summary,
            original_lines,
            original_bytes,
            truncated_for_mclogs: truncated,
        }
    })
    .await
    .map_err(|e| UiErrorPayload::from(AppError::Internal(format!("日志脱敏预览异常: {e}"))))?;

    Ok(preview)
}

#[tauri::command]
pub async fn upload_redacted_log_mclogs_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    relative_path: Option<String>,
    keep_server_ips: bool,
) -> Result<MclogsUploadResultDto, UiErrorPayload> {
    let raw = gather_log_text_for_export(state.inner(), &instance_id, relative_path.as_deref())
        .await
        .map_err(UiErrorPayload::from)?;
    let ctx = build_redaction_context(state.inner(), &instance_id, keep_server_ips);
    upload_to_mclogs(&state.net, &raw, &ctx)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn export_diagnostic_bundle_cmd(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<DiagnosticExportDto, UiErrorPayload> {
    let inst = state
        .db
        .get_instance(&instance_id)
        .await
        .map_err(UiErrorPayload::from)?
        .ok_or_else(|| {
            UiErrorPayload::from(AppError::Validation(format!("找不到实例: {instance_id}")))
        })?;
    let components = state
        .db
        .list_instance_components(&instance_id)
        .await
        .map_err(UiErrorPayload::from)?;
    let mods = state
        .db
        .list_instance_files_with_blobs(&instance_id, None)
        .await
        .map_err(UiErrorPayload::from)?;
    let mem_log = state
        .processes
        .recent_logs(&instance_id)
        .into_iter()
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join("\n");

    let instance_root = state.paths.instances_dir.join(&inst.id);
    let game_dir = resolve_game_dir(&state.paths, &inst);
    let ctx = build_redaction_context(state.inner(), &instance_id, false);

    tokio::task::spawn_blocking(move || {
        export_diagnostic_bundle_zip(
            &instance_root,
            &game_dir,
            &inst,
            &components,
            &mods,
            &mem_log,
            &ctx,
        )
    })
    .await
    .map_err(|e| UiErrorPayload::from(AppError::Internal(format!("导出诊断包线程异常: {e}"))))?
    .map_err(UiErrorPayload::from)
}
