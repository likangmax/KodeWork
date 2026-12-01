#![forbid(unsafe_code)]

use crate::{AppError, AppState};
use kodework_domain::{Host, HostId, TailscaleConfig, TailscaleMode};
use kodework_secrets::SecretStore;
use tauri::State;

#[derive(serde::Serialize)]
pub(crate) struct TailscaleRuntimeInfo {
    cli_available: bool,
    daemon_available: bool,
    bundled: bool,
    bundled_version: &'static str,
}

/// Warms the optional managed network path before the user presses Connect.
/// This is deliberately separate from SSH authentication: it may start the
/// private userspace daemon and populate its short-lived status cache, but it
/// never opens a remote session. Concurrent calls are serialized by the
/// runtime lifecycle lock, so a connect racing the warm-up reuses the result.
#[tauri::command]
pub(crate) async fn prepare_host_network(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<(), String> {
    let host = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?
        .get_host(host_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "host does not exist".to_string())?;
    let Some(config) = host
        .tailscale
        .as_ref()
        .filter(|config| config.enabled && config.mode == TailscaleMode::EmbeddedUserspace)
    else {
        return Ok(());
    };
    let key = config
        .auth_key_ref
        .as_ref()
        .filter(|reference| crate::secrets::is_managed_reference(reference))
        .map(|reference| {
            state
                .secrets
                .lock()
                .map_err(|_| AppError::StatePoisoned.to_string())?
                .get(reference)
                .map(|secret| zeroize::Zeroizing::new(secret.expose().to_vec()))
                .map_err(|error| format!("Tailscale auth key lookup failed: {error}"))
        })
        .transpose()?;
    state
        .tailscale
        .ensure(config, key.as_ref().map(|value| value.as_slice()))
        .await
        .map(|_| ())
        .map_err(|error| format!("Tailscale userspace startup failed: {error}"))
}

#[tauri::command]
pub(crate) async fn tailscale_status(
    state: State<'_, AppState>,
    host_id: Option<HostId>,
) -> Result<kodework_tailscale::TailscaleStatus, String> {
    let config = if let Some(host_id) = host_id {
        state
            .database
            .lock()
            .map_err(|_| AppError::StatePoisoned.to_string())?
            .get_host(host_id)
            .map_err(|error| error.to_string())?
            .and_then(|host| host.tailscale)
    } else {
        None
    };
    state
        .tailscale
        .status_for_config(config.as_ref())
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn tailscale_runtime_info(state: State<'_, AppState>) -> TailscaleRuntimeInfo {
    let (cli, daemon) = state.tailscale.component_paths();
    let same_as_app = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .zip(cli.parent().map(std::path::Path::to_path_buf))
        .is_some_and(|(app_dir, cli_dir)| app_dir == cli_dir);
    let dev_sidecar =
        cli.starts_with(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries"));
    let bundled = cli.is_file() && (same_as_app || dev_sidecar);
    TailscaleRuntimeInfo {
        cli_available: cli.is_file(),
        daemon_available: daemon.is_file(),
        bundled,
        bundled_version: "1.102.2",
    }
}

/// Stores a Tailscale auth key in the native OS credential store and associates
/// only its opaque reference with the selected host. The key is accepted once
/// over IPC and zeroized on return; it is never persisted in SQLite/logs.
#[tauri::command]
pub(crate) fn save_tailscale_auth_key(
    state: State<'_, AppState>,
    host_id: HostId,
    auth_key: String,
) -> Result<Host, String> {
    use kodework_domain::CredentialRef;
    use zeroize::Zeroizing;

    let auth_key = Zeroizing::new(auth_key);
    if auth_key.is_empty() || auth_key.chars().any(char::is_whitespace) {
        return Err("Tailscale auth key must be non-empty and contain no whitespace".into());
    }
    let mut host = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?
        .get_host(host_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "host does not exist".to_string())?;
    let config = host.tailscale.get_or_insert(TailscaleConfig {
        enabled: true,
        mode: TailscaleMode::SystemDaemon,
        device_name: None,
        auth_key_ref: None,
        state_dir: None,
    });
    config.enabled = true;
    let reference = CredentialRef {
        provider: crate::secrets::provider(),
        opaque_id: format!("tailscale-auth/{}", host.id.as_uuid()),
    };
    let previous_reference = config
        .auth_key_ref
        .clone()
        .filter(crate::secrets::is_managed_reference);
    let previous_secret = config
        .auth_key_ref
        .as_ref()
        .filter(|old| crate::secrets::is_managed_reference(old))
        .and_then(|old| {
            state
                .secrets
                .lock()
                .ok()
                .and_then(|store| store.get(old).ok())
                .map(|secret| zeroize::Zeroizing::new(secret.expose().to_vec()))
        });
    state
        .secrets
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?
        .put(reference.clone(), auth_key.as_bytes())
        .map_err(|error| format!("Tailscale auth key write failed: {error}"))?;
    config.auth_key_ref = Some(reference.clone());
    if let Err(error) = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?
        .upsert_host(&host)
    {
        if let Ok(mut secrets) = state.secrets.lock() {
            if let Some(previous_secret) = previous_secret {
                let _ = secrets.put(reference.clone(), previous_secret.as_slice());
            } else {
                let _ = secrets.delete(&reference);
            }
        }
        return Err(error.to_string());
    }
    if let Some(previous_reference) = previous_reference {
        if previous_reference != reference {
            if let Ok(mut secrets) = state.secrets.lock() {
                let _ = secrets.delete(&previous_reference);
            }
        }
    }
    Ok(host)
}
