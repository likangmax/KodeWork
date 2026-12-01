#![forbid(unsafe_code)]

use crate::AppState;
use kodework_domain::HostId;
use tauri::State;

#[tauri::command]
pub(crate) async fn open_pane(
    state: State<'_, AppState>,
    host_id: HostId,
    cols: u32,
    rows: u32,
) -> Result<(u32, u32), String> {
    state.sessions.open_pane(host_id, cols, rows).await
}

#[tauri::command]
pub(crate) fn close_pane(
    state: State<'_, AppState>,
    host_id: HostId,
    pane_id: u32,
) -> Result<(), String> {
    state.sessions.close_pane(host_id, pane_id)
}

#[tauri::command]
pub(crate) async fn send_input(
    state: State<'_, AppState>,
    host_id: HostId,
    pane_id: u32,
    data: Vec<u8>,
) -> Result<(), String> {
    state.sessions.send_input(host_id, pane_id, &data).await
}

#[tauri::command]
pub(crate) async fn resize_pty(
    state: State<'_, AppState>,
    host_id: HostId,
    pane_id: u32,
    cols: u32,
    rows: u32,
) -> Result<(), String> {
    state.sessions.resize(host_id, pane_id, cols, rows).await
}

/// Subscribes the renderer to terminal events for a host. The events flow
/// through a bounded Tauri Channel; the pump task dies with the session.
#[tauri::command]
pub(crate) async fn session_subscribe(
    state: State<'_, AppState>,
    host_id: HostId,
    channel: Option<u32>,
    on_event: tauri::ipc::Channel<kodework_ssh::handler::SessionEvent>,
) -> Result<(), String> {
    let mut events = state
        .sessions
        .subscribe(host_id, channel)
        .ok_or_else(|| "no session for host".to_string())?;
    tauri::async_runtime::spawn(async move {
        while let Some(event) = events.recv().await {
            if on_event.send(event).is_err() {
                break;
            }
        }
    });
    Ok(())
}
