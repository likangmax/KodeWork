#![forbid(unsafe_code)]

use crate::AppState;
use tauri::State;

#[tauri::command]
pub(crate) fn local_terminal_capabilities() -> kodework_local_pty::LocalTerminalCapabilities {
    kodework_local_pty::LocalTerminalManager::capabilities()
}

#[tauri::command]
pub(crate) fn local_terminal_open(
    state: State<'_, AppState>,
    kind: kodework_local_pty::LocalTerminalKind,
    distribution: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<kodework_local_pty::LocalTerminalDescriptor, String> {
    state
        .local_terminals
        .open(kind, distribution, cols, rows)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn local_terminal_subscribe(
    state: State<'_, AppState>,
    id: u32,
    on_event: tauri::ipc::Channel<kodework_local_pty::LocalTerminalEvent>,
) -> Result<(), String> {
    let mut events = state
        .local_terminals
        .subscribe(id)
        .map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn(async move {
        while let Some(event) = events.recv().await {
            if on_event.send(event).is_err() {
                break;
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub(crate) fn local_terminal_write(
    state: State<'_, AppState>,
    id: u32,
    data: Vec<u8>,
) -> Result<(), String> {
    state
        .local_terminals
        .write(id, &data)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn local_terminal_resize(
    state: State<'_, AppState>,
    id: u32,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state
        .local_terminals
        .resize(id, cols, rows)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn local_terminal_close(state: State<'_, AppState>, id: u32) -> Result<(), String> {
    state
        .local_terminals
        .close(id)
        .map_err(|error| error.to_string())
}
