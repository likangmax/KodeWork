#![forbid(unsafe_code)]

/// Enables or disables start-on-login (per-user startup entry).
#[tauri::command]
pub(crate) async fn set_autostart(app: tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    if enabled {
        manager.enable().map_err(|error| error.to_string())?;
    } else {
        manager.disable().map_err(|error| error.to_string())?;
    }
    Ok(manager.is_enabled().unwrap_or(false))
}

/// Reports whether start-on-login is currently enabled.
#[tauri::command]
pub(crate) fn autostart_status(app: tauri::AppHandle) -> bool {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().unwrap_or(false)
}
