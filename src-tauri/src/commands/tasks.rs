use std::sync::Arc;

use core_types::{TaskBusFrame, UiErrorPayload};
use tauri::State;
use tauri::ipc::Channel;

use crate::state::{AppState, cancel_stream_subscription_if_matches, replace_stream_subscription};
use crate::task_bus::attach_channel_sampler;

#[tauri::command]
pub async fn subscribe_task_bus(
    state: State<'_, Arc<AppState>>,
    include_subtasks: bool,
    subscription_id: String,
    channel: Channel<TaskBusFrame>,
) -> Result<(), UiErrorPayload> {
    let next_token = replace_stream_subscription(&state.task_bus_sampler_token, subscription_id);
    attach_channel_sampler(state.tasks.clone(), include_subtasks, next_token, channel)
        .map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn unsubscribe_task_bus(
    state: State<'_, Arc<AppState>>,
    subscription_id: String,
) -> Result<(), UiErrorPayload> {
    cancel_stream_subscription_if_matches(&state.task_bus_sampler_token, &subscription_id);
    Ok(())
}

#[tauri::command]
pub async fn pause_task(
    state: State<'_, Arc<AppState>>,
    task_id: String,
) -> Result<bool, UiErrorPayload> {
    state.tasks.pause(&task_id).map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn resume_task(
    state: State<'_, Arc<AppState>>,
    task_id: String,
) -> Result<bool, UiErrorPayload> {
    state.tasks.resume(&task_id).map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn cancel_task(
    state: State<'_, Arc<AppState>>,
    task_id: String,
) -> Result<bool, UiErrorPayload> {
    state.tasks.cancel(&task_id).map_err(UiErrorPayload::from)
}

#[tauri::command]
pub async fn dismiss_task(
    state: State<'_, Arc<AppState>>,
    task_id: String,
) -> Result<bool, UiErrorPayload> {
    state.tasks.dismiss(&task_id).map_err(UiErrorPayload::from)
}
