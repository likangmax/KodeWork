#![forbid(unsafe_code)]

use crate::AppState;
use kodework_domain::HostId;
use tauri::State;

/// Opens an SSH local port forward.
#[tauri::command]
pub(crate) async fn tunnel_open(
    state: State<'_, AppState>,
    host_id: HostId,
    local_port: u16,
    remote_host: String,
    remote_port: u16,
) -> Result<kodework_core::tunnel::TunnelInfo, String> {
    state
        .sessions
        .open_tunnel(host_id, local_port, &remote_host, remote_port)
        .await
}

/// Closes a tunnel (idempotent).
#[tauri::command]
pub(crate) async fn tunnel_close(
    state: State<'_, AppState>,
    tunnel_id: kodework_domain::TunnelId,
) -> Result<(), String> {
    state.sessions.close_tunnel(tunnel_id).await
}

/// Lists all tunnels.
#[tauri::command]
pub(crate) fn tunnel_list(state: State<'_, AppState>) -> Vec<kodework_core::tunnel::TunnelInfo> {
    state.sessions.list_tunnels()
}
