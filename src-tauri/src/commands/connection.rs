#![forbid(unsafe_code)]

use crate::services::connect::connect_host_inner_with_profile;
use crate::AppState;
use kodework_core::session::ConnectError;
use kodework_domain::{ConnectionState, Host, HostId};
use tauri::State;

/// Connects to a host. Passwords are a one-shot in-memory credential:
/// the renderer sends it once over IPC for this connection only, the
/// Rust side zeroizes it after use, and it is never persisted to disk,
/// SQLite, logs or React state beyond the in-flight dialog.
#[tauri::command]
pub(crate) async fn connect_host(
    state: State<'_, AppState>,
    host: Host,
    password: Option<String>,
) -> Result<String, ConnectError> {
    connect_host_inner_with_profile(&state, host, password, true).await
}

#[tauri::command]
pub(crate) async fn disconnect_host(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<(), String> {
    // Wake any pending host-key/OTP request before the connect/disconnect
    // mutex; a modal must not keep an abandoned connection alive.
    state.host_key.cancel_for_owner(host_id);
    state.keyboard_interactive.cancel_for_owner(host_id);
    if let Ok(mut active) = state.reconnecting.lock() {
        active.remove(&host_id);
    }
    if let Ok(mut profiles) = state.reconnect_profiles.lock() {
        profiles.remove(&host_id);
    }
    state.sessions.disconnect(host_id).await
}

#[tauri::command]
pub(crate) fn session_state(state: State<'_, AppState>, host_id: HostId) -> ConnectionState {
    state.sessions.state(host_id)
}

/// Streams native connection snapshots. The renderer observes this channel;
/// it does not schedule retries or maintain a lifecycle polling loop.
#[tauri::command]
pub(crate) async fn session_runtime_subscribe(
    state: State<'_, AppState>,
    host_id: HostId,
    on_event: tauri::ipc::Channel<kodework_core::session::ConnectionRuntimeSnapshot>,
) -> Result<(), String> {
    let sessions = state.sessions.clone();
    tauri::async_runtime::spawn(async move {
        let mut previous = None;
        let mut last_delivery = std::time::Instant::now() - std::time::Duration::from_secs(5);
        loop {
            let snapshot = sessions.runtime_snapshot(host_id);
            if previous != Some(snapshot)
                || last_delivery.elapsed() >= std::time::Duration::from_secs(5)
            {
                if on_event.send(snapshot).is_err() {
                    break;
                }
                previous = Some(snapshot);
                last_delivery = std::time::Instant::now();
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    });
    Ok(())
}
