#![forbid(unsafe_code)]

use crate::AppState;
use kodework_domain::HostId;
use tauri::State;

/// Lists remote tmux sessions.
#[tauri::command]
pub(crate) async fn tmux_list(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<Vec<kodework_core::session::TmuxSession>, String> {
    state.sessions.tmux_list(host_id).await
}

/// Creates a detached tmux session.
#[tauri::command]
pub(crate) async fn tmux_new(
    state: State<'_, AppState>,
    host_id: HostId,
    name: String,
) -> Result<(), String> {
    state.sessions.tmux_new(host_id, &name).await
}

/// Kills a remote tmux session (idempotent).
#[tauri::command]
pub(crate) async fn tmux_kill(
    state: State<'_, AppState>,
    host_id: HostId,
    name: String,
) -> Result<(), String> {
    state.sessions.tmux_kill(host_id, &name).await
}

/// Detects Herdr on the remote host; returns the version string.
#[tauri::command]
pub(crate) async fn herdr_detect(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<String, String> {
    let client = state.sessions.herdr_client(host_id);
    client.detect().await.map_err(|error| error.to_string())
}

/// Lists live Herdr agents.
#[tauri::command]
pub(crate) async fn herdr_agents(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<Vec<kodework_herdr::cli::HerdrAgentInfo>, String> {
    let client = state.sessions.herdr_client(host_id);
    client.agents().await.map_err(|error| error.to_string())
}

/// Focuses the PTY on the Herdr TUI.
#[tauri::command]
pub(crate) async fn herdr_attach(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<(), String> {
    state.sessions.herdr_attach(host_id).await
}

/// Bridges the remote herdr socket to a local loopback port.
#[tauri::command]
pub(crate) async fn herdr_bridge(
    state: State<'_, AppState>,
    host_id: HostId,
    local_port: u16,
) -> Result<kodework_core::session::HerdrBridgeInfo, String> {
    state.sessions.herdr_bridge(host_id, local_port).await
}

/// Stops the remote socat bridge.
#[tauri::command]
pub(crate) async fn herdr_bridge_stop_by_id(
    state: State<'_, AppState>,
    host_id: HostId,
    bridge_id: kodework_domain::BridgeId,
) -> Result<(), String> {
    state
        .sessions
        .herdr_bridge_stop_by_id(host_id, bridge_id)
        .await
}

/// Detects remote yazi.
#[tauri::command]
pub(crate) async fn yazi_available(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<bool, String> {
    state.sessions.yazi_available(host_id).await
}

/// Launches yazi in pane 0.
#[tauri::command]
pub(crate) async fn yazi_attach(state: State<'_, AppState>, host_id: HostId) -> Result<(), String> {
    state.sessions.yazi_attach(host_id).await
}
