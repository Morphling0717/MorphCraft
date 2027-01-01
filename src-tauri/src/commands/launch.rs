use std::sync::Arc;

use core_launcher::{GameLogBatch, LaunchTargetOverride, RunningInstanceInfo};
use core_types::{AppError, AppResult, UiErrorPayload};
use tauri::State;
use tauri::ipc::Channel;
use tracing::debug;

use crate::state::{AppState, cancel_stream_subscription_if_matches, replace_stream_subscription};

pub(crate) async fn launch_instance_inner(
    state: &Arc<AppState>,
    instance_id: &str,
    account_id: Option<String>,
    target_override: Option<LaunchTargetOverride>,
) -> AppResult<RunningInstanceInfo> {
    let instance = state
        .db
        .get_instance(instance_id)
        .await?
        .ok_or_else(|| AppError::Validation(format!("实例不存在：{instance_id}")))?;

    let target_acc_id = account_id.or_else(|| instance.bound_account_id.clone());
    let account = match target_acc_id {
        Some(aid) => state.db.get_account(&aid).await?,
        None => state.db.get_default_account().await?,
    }
    .ok_or_else(|| {
        AppError::Auth(
            "尚未添加任何游戏账号，请先前往「账号」创建一个离线账号或登录正版/外置账号。"
                .to_string(),
        )
    })?;

    let ms_cid = state.secrets.read().ms_client_id().map(ToString::to_string);

    state
        .processes
        .launch_instance_with_target(
            &state.db,
            &state.net,
            &state.paths,
            &state.tasks,
            &state.instance_locks,
            &state.vault,
            &state.claims,
            ms_cid.as_deref(),
            &instance,
            &account,
            target_override,
        )
        .await
}

#[tauri::command]
pub async fn launch_instance(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    account_id: Option<String>,
) -> Result<RunningInstanceInfo, UiErrorPayload> {
    launch_instance_inner(state.inner(), &instance_id, account_id, None)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn stop_instance(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
) -> Result<bool, UiErrorPayload> {
    state
        .processes
        .stop_instance(&state.db, &instance_id)
        .await
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn subscribe_game_logs(
    state: State<'_, Arc<AppState>>,
    instance_id: String,
    subscription_id: String,
    channel: Channel<GameLogBatch>,
) -> Result<(), UiErrorPayload> {
    let next_token = replace_stream_subscription(&state.log_sampler_token, subscription_id);

    let history = state.processes.recent_logs(&instance_id);
    let mut last_sent_seq_id = history.last().map(|l| l.seq_id.get()).unwrap_or(0);
    if !history.is_empty() {
        let _ = channel.send(GameLogBatch {
            instance_id: instance_id.clone(),
            lines: history,
        });
    }

    let procs_for_stream = state.processes.clone();
    let mut rx = state.processes.subscribe_logs();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                () = next_token.cancelled() => {
                    debug!("Game log sampler superseded by newer subscription; stopping cleanly");
                    break;
                }
                recv = rx.recv() => {
                    match recv {
                        Ok(mut batch) => {
                            if batch.instance_id != instance_id {
                                continue;
                            }
                            batch.lines.retain(|l| l.seq_id.get() > last_sent_seq_id);
                            if batch.lines.is_empty() {
                                continue;
                            }
                            if let Some(last) = batch.lines.last() {
                                last_sent_seq_id = last.seq_id.get();
                            }
                            if channel.send(batch).is_err() {
                                debug!("Game log IPC channel closed by frontend");
                                break;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            let catchup =
                                procs_for_stream.recent_logs_since(&instance_id, last_sent_seq_id);
                            if !catchup.is_empty() {
                                if let Some(last) = catchup.last() {
                                    last_sent_seq_id = last.seq_id.get();
                                }
                                if channel
                                    .send(GameLogBatch {
                                        instance_id: instance_id.clone(),
                                        lines: catchup,
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    Ok(())
}

#[tauri::command]
pub async fn unsubscribe_game_logs(
    state: State<'_, Arc<AppState>>,
    subscription_id: String,
) -> Result<(), UiErrorPayload> {
    cancel_stream_subscription_if_matches(&state.log_sampler_token, &subscription_id);
    Ok(())
}
