#![forbid(unsafe_code)]

use crate::{AppError, AppState};
use kodework_core::session::{ConnectError, ConnectErrorKind};
use kodework_domain::{
    validate_host, AuthenticationMode, ConnectionState, Host, HostId, TailscaleConfig,
    TailscaleMode,
};
use kodework_secrets::SecretStore;
use kodework_ssh::connection::AuthMethod;
use kodework_ssh::host_key::{HostKeyDecision, HostKeyRequest};
use tauri::{Manager, State};

#[derive(serde::Serialize)]
pub(crate) struct TailscaleRuntimeInfo {
    cli_available: bool,
    daemon_available: bool,
    bundled: bool,
    bundled_version: &'static str,
}

#[tauri::command]
pub(crate) fn list_hosts(state: State<'_, AppState>) -> Result<Vec<Host>, String> {
    state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?
        .list_hosts()
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn save_host(state: State<'_, AppState>, mut host: Host) -> Result<(), String> {
    // Renderer state is editable data, not an authority for credential
    // references. Preserve the server-owned SSH credential and Tailscale
    // auth-key reference so a stale/tampered IPC payload cannot point this
    // host at another host's secret. The dedicated credential commands remain
    // the only way to create or replace those references.
    let existing = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?
        .get_host(host.id)
        .map_err(|error| error.to_string())?;
    let (previous_auth_ref, previous_tailscale_ref, previous_jump_ref) =
        if let Some(existing) = existing {
            let previous_auth_ref = existing.auth_ref.clone();
            // A credential has meaning only inside its authentication mode. Never
            // reinterpret a saved password as a private-key passphrase (or vice
            // versa) after the renderer changes the mode.
            host.auth_ref = if existing.auth_mode == host.auth_mode {
                existing.auth_ref.clone()
            } else {
                None
            };
            let previous = existing
                .tailscale
                .as_ref()
                .and_then(|config| config.auth_key_ref.clone());
            if let Some(config) = host.tailscale.as_mut() {
                config.auth_key_ref = previous.clone();
            }
            let previous_jump = existing
                .jump
                .as_ref()
                .and_then(|jump| jump.auth_ref.clone());
            if let Some(jump) = host.jump.as_mut() {
                jump.auth_ref = existing
                    .jump
                    .as_ref()
                    .filter(|old| old.auth_mode == jump.auth_mode)
                    .and(previous_jump.clone());
            }
            (previous_auth_ref, previous, previous_jump)
        } else {
            // New hosts cannot import credential references supplied by the
            // renderer; those must be created by the dedicated commands.
            host.auth_ref = None;
            if let Some(config) = host.tailscale.as_mut() {
                config.auth_key_ref = None;
            }
            if let Some(jump) = host.jump.as_mut() {
                jump.auth_ref = None;
            }
            (None, None, None)
        };
    validate_host(&host).map_err(|error| AppError::InvalidHost(error).to_string())?;
    state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?
        .upsert_host(&host)
        .map_err(|error| error.to_string())?;

    if previous_auth_ref.as_ref() != host.auth_ref.as_ref() {
        if let Some(reference) = previous_auth_ref
            .as_ref()
            .filter(|reference| crate::secrets::is_managed_reference(reference))
        {
            if let Ok(mut secrets) = state.secrets.lock() {
                let _ = secrets.delete(reference);
            }
        }
    }

    // If the user explicitly removed the Tailscale section, delete the old
    // Windows credential after the database commit. This ordering keeps the
    // persisted host authoritative if the database write fails.
    let current_tailscale_ref = host
        .tailscale
        .as_ref()
        .and_then(|config| config.auth_key_ref.as_ref());
    if previous_tailscale_ref.as_ref() != current_tailscale_ref {
        if let Some(reference) = previous_tailscale_ref
            .as_ref()
            .filter(|reference| crate::secrets::is_managed_reference(reference))
        {
            if let Ok(mut secrets) = state.secrets.lock() {
                let _ = secrets.delete(reference);
            }
        }
    }
    let current_jump_ref = host.jump.as_ref().and_then(|jump| jump.auth_ref.as_ref());
    if previous_jump_ref.as_ref() != current_jump_ref {
        if let Some(reference) = previous_jump_ref
            .as_ref()
            .filter(|reference| crate::secrets::is_managed_reference(reference))
        {
            if let Ok(mut secrets) = state.secrets.lock() {
                let _ = secrets.delete(reference);
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn delete_host(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<bool, String> {
    let (auth_ref, tailscale_auth_ref, jump_auth_ref, run_count) = {
        let db = state
            .database
            .lock()
            .map_err(|_| AppError::StatePoisoned.to_string())?;
        let refs = db
            .get_host(host_id)
            .map_err(|error| error.to_string())?
            .map(|host| {
                (
                    host.auth_ref,
                    host.tailscale.and_then(|config| config.auth_key_ref),
                    host.jump.and_then(|jump| jump.auth_ref),
                )
            })
            .unwrap_or((None, None, None));
        let run_count = kodework_storage::repositories::RunRepository::new(db.connection())
            .count_by_host(host_id)
            .map_err(|error| error.to_string())?;
        (refs.0, refs.1, refs.2, run_count)
    };
    if run_count > 0 {
        return Err(format!(
            "无法删除工作站：该工作站仍有 {run_count} 条运行历史。请先保留或清理运行历史后再删除。"
        ));
    }
    // Deleting a host must not leave an SSH transport, tunnel or PTY alive
    // after its persistent record and credential references are gone.
    state.host_key.cancel_for_owner(host_id);
    state.keyboard_interactive.cancel_for_owner(host_id);
    if let Ok(mut active) = state.reconnecting.lock() {
        active.remove(&host_id);
    }
    if let Ok(mut profiles) = state.reconnect_profiles.lock() {
        profiles.remove(&host_id);
    }
    let _ = state.sessions.disconnect(host_id).await;
    let deleted = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?
        .delete_host(host_id)
        .map_err(|error| error.to_string())?;
    if deleted {
        if let Some(reference) = auth_ref
            .as_ref()
            .filter(|reference| crate::secrets::is_managed_reference(reference))
        {
            // The database deletion is authoritative. Credential cleanup is
            // best-effort because the store can be unavailable during logoff.
            let _ = state
                .secrets
                .lock()
                .map_err(|_| AppError::StatePoisoned.to_string())?
                .delete(reference);
        }
        if let Some(reference) = tailscale_auth_ref
            .as_ref()
            .filter(|reference| crate::secrets::is_managed_reference(reference))
        {
            let _ = state
                .secrets
                .lock()
                .map_err(|_| AppError::StatePoisoned.to_string())?
                .delete(reference);
        }
        if let Some(reference) = jump_auth_ref
            .as_ref()
            .filter(|reference| crate::secrets::is_managed_reference(reference))
        {
            let _ = state
                .secrets
                .lock()
                .map_err(|_| AppError::StatePoisoned.to_string())?
                .delete(reference);
        }
    }
    Ok(deleted)
}

/// Stores a host password in the native OS credential store and writes only its
/// opaque reference to SQLite. If the database update fails, the secret write
/// is rolled back so no orphan is created.
#[tauri::command]
pub(crate) fn save_host_password(
    state: State<'_, AppState>,
    host: Host,
    password: String,
) -> Result<Host, String> {
    use kodework_domain::CredentialRef;
    use zeroize::Zeroizing;

    // Only the password is supplied by this command. Reload the host so an
    // IPC caller cannot combine a valid host id with altered endpoints or
    // Tailscale references while storing a credential.
    let mut host = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?
        .get_host(host.id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "host does not exist".to_string())?;
    validate_host(&host).map_err(|error| AppError::InvalidHost(error).to_string())?;
    let password = Zeroizing::new(password);
    if password.is_empty() {
        return Err("password must not be empty".to_string());
    }
    let previous_reference = host.auth_ref.clone();
    let credential_kind = match host.auth_mode {
        AuthenticationMode::Password => "ssh-password",
        AuthenticationMode::PublicKey => "ssh-key-passphrase",
        AuthenticationMode::SshAgent | AuthenticationMode::KeyboardInteractive => {
            return Err("selected authentication mode does not accept a saved password".into());
        }
    };
    let reference = CredentialRef {
        provider: crate::secrets::provider(),
        opaque_id: format!("{credential_kind}/{}", host.id.as_uuid()),
    };
    // The reference is deterministic, so replacing a credential can overwrite
    // the only copy of the old value. Keep the previous bytes until the DB
    // transaction succeeds, then restore them if SQLite rejects the update.
    let previous_secret = if previous_reference.as_ref() == Some(&reference) {
        state
            .secrets
            .lock()
            .ok()
            .and_then(|store| store.get(&reference).ok())
            .map(|secret| Zeroizing::new(secret.expose().to_vec()))
    } else {
        None
    };
    {
        let mut secrets = state
            .secrets
            .lock()
            .map_err(|_| AppError::StatePoisoned.to_string())?;
        secrets
            .put(reference.clone(), password.as_bytes())
            .map_err(|error| format!("credential write failed: {error}"))?;
    }
    host.auth_ref = Some(reference.clone());
    let stored = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?
        .upsert_host(&host);
    if let Err(error) = stored {
        if let Ok(mut secrets) = state.secrets.lock() {
            if let Some(previous_secret) = previous_secret {
                let _ = secrets.put(reference.clone(), previous_secret.as_slice());
            } else {
                let _ = secrets.delete(&reference);
            }
        }
        return Err(error.to_string());
    }
    if previous_reference.as_ref() != Some(&reference) {
        if let Some(previous) = previous_reference
            .as_ref()
            .filter(|value| crate::secrets::is_managed_reference(value))
        {
            if let Ok(mut secrets) = state.secrets.lock() {
                let _ = secrets.delete(previous);
            }
        }
    }
    Ok(host)
}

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

async fn connect_host_inner_with_profile(
    state: &AppState,
    host: Host,
    password: Option<String>,
    register_reconnect_profile: bool,
) -> Result<String, ConnectError> {
    // The renderer may hold a stale or tampered copy of a Host.  Resolve the
    // authoritative record by id before selecting credentials or addresses;
    // otherwise an IPC caller could combine one host's credential reference
    // with another host's endpoint.
    let host = state
        .database
        .lock()
        .map_err(|_| ConnectError {
            kind: ConnectErrorKind::Internal,
            detail: AppError::StatePoisoned.to_string(),
        })?
        .get_host(host.id)
        .map_err(|error| ConnectError {
            kind: ConnectErrorKind::Internal,
            detail: error.to_string(),
        })?
        .ok_or_else(|| ConnectError {
            kind: ConnectErrorKind::InvalidConfiguration,
            detail: "host does not exist".to_string(),
        })?;
    validate_host(&host).map_err(|error| ConnectError {
        kind: ConnectErrorKind::InvalidConfiguration,
        detail: AppError::InvalidHost(error).to_string(),
    })?;
    // Embedded userspace mode is the only mode Kodework starts itself. A
    // missing/invalid auth key is reported before SSH address resolution so
    // the user sees a Tailscale error rather than an opaque network timeout.
    let _tailscale_key = if let Some(config) = host
        .tailscale
        .as_ref()
        .filter(|config| config.enabled && config.mode == TailscaleMode::EmbeddedUserspace)
    {
        let key = config
            .auth_key_ref
            .as_ref()
            .filter(|reference| crate::secrets::is_managed_reference(reference))
            .map(|reference| {
                state
                    .secrets
                    .lock()
                    .map_err(|_| ConnectError {
                        kind: ConnectErrorKind::Internal,
                        detail: AppError::StatePoisoned.to_string(),
                    })?
                    .get(reference)
                    .map(|secret| zeroize::Zeroizing::new(secret.expose().to_vec()))
                    .map_err(|error| ConnectError {
                        kind: ConnectErrorKind::Tailscale,
                        detail: format!("Tailscale auth key lookup failed: {error}"),
                    })
            })
            .transpose()?;
        state
            .tailscale
            .ensure(config, key.as_ref().map(|value| value.as_slice()))
            .await
            .map_err(|error| ConnectError {
                kind: ConnectErrorKind::Tailscale,
                detail: format!("Tailscale userspace startup failed: {error}"),
            })?;
        key
    } else {
        None
    };
    let supplied_secret = password
        .filter(|value| !value.is_empty())
        .map(|value| kodework_ssh::connection::ZeroizingVec::new(value.into_bytes()));
    let auth = resolve_auth_methods(
        state,
        host.auth_mode,
        host.private_key_path.as_deref(),
        host.auth_ref.as_ref(),
        supplied_secret,
    )?;
    let jump_auth = host
        .jump
        .as_ref()
        .map(|jump| {
            resolve_auth_methods(
                state,
                jump.auth_mode,
                jump.private_key_path.as_deref(),
                jump.auth_ref.as_ref(),
                None,
            )
        })
        .transpose()?;
    // Supersede approvals from any earlier connection generation.
    // Cancel before acquiring SessionManager's per-host connect mutex.
    state.host_key.cancel_for_owner(host.id);
    state.keyboard_interactive.cancel_for_owner(host.id);
    let outcome = state
        .sessions
        .connect_with_jump_auth_typed(&host, auth, jump_auth)
        .await?;
    match outcome {
        kodework_core::session::SessionOutcome::Connected { generation, .. } => {
            if register_reconnect_profile {
                if let Ok(mut profiles) = state.reconnect_profiles.lock() {
                    profiles.insert(host.id);
                }
            }
            Ok(format!("connected; generation {generation}"))
        }
        kodework_core::session::SessionOutcome::Failed { reason, .. } => Err(ConnectError {
            kind: ConnectErrorKind::Internal,
            detail: reason,
        }),
    }
}

/// Starts the native, process-owned reconnect supervisor. The renderer may
/// observe `session_state`, but it no longer owns retry timing or lifecycle.
pub(crate) fn start_connection_supervisor(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let retry_schedule =
            std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::<
                HostId,
                (u32, std::time::Instant),
            >::new()));
        let mut observed_wake_epoch = app
            .state::<AppState>()
            .reconnect_wake_epoch
            .load(std::sync::atomic::Ordering::SeqCst);
        loop {
            let wake_epoch = app
                .state::<AppState>()
                .reconnect_wake_epoch
                .load(std::sync::atomic::Ordering::SeqCst);
            if wake_epoch != observed_wake_epoch {
                observed_wake_epoch = wake_epoch;
                if let Ok(mut schedule) = retry_schedule.lock() {
                    schedule.clear();
                }
            }
            let host_ids = {
                let state = app.state::<AppState>();
                state
                    .reconnect_profiles
                    .lock()
                    .map(|profiles| profiles.iter().copied().collect::<Vec<_>>())
                    .unwrap_or_default()
            };
            for host_id in host_ids {
                let state = app.state::<AppState>();
                if state.sessions.state(host_id) != ConnectionState::Reconnecting {
                    if let Ok(mut schedule) = retry_schedule.lock() {
                        schedule.remove(&host_id);
                    }
                    continue;
                }
                let retry_is_due = retry_schedule
                    .lock()
                    .map(|schedule| {
                        schedule
                            .get(&host_id)
                            .is_none_or(|(_, due)| std::time::Instant::now() >= *due)
                    })
                    .unwrap_or(false);
                if !retry_is_due {
                    continue;
                }
                let acquired = state
                    .reconnecting
                    .lock()
                    .map(|mut active| active.insert(host_id))
                    .unwrap_or(false);
                if !acquired {
                    continue;
                }
                let app_for_attempt = app.clone();
                let retry_schedule_for_attempt = retry_schedule.clone();
                tauri::async_runtime::spawn(async move {
                    let result = reconnect_host_inner(&app_for_attempt, host_id).await;
                    if let Some(state) = app_for_attempt.try_state::<AppState>() {
                        if let Ok(mut active) = state.reconnecting.lock() {
                            active.remove(&host_id);
                        }
                        if let Err(error) = result {
                            let profile_active = state
                                .reconnect_profiles
                                .lock()
                                .map(|profiles| profiles.contains(&host_id))
                                .unwrap_or(false);
                            if profile_active {
                                if matches!(
                                    error.kind,
                                    ConnectErrorKind::CredentialRequired
                                        | ConnectErrorKind::Authentication
                                ) {
                                    if let Err(state_error) =
                                        state.sessions.mark_waiting_for_credential(host_id)
                                    {
                                        eprintln!(
                                            "failed to mark host {host_id:?} waiting for credential: {state_error}"
                                        );
                                    }
                                    if let Ok(mut schedule) = retry_schedule_for_attempt.lock() {
                                        schedule.remove(&host_id);
                                    }
                                } else if error.kind.retryable() {
                                    // A bounded attempt batch must not turn a
                                    // transient outage into a terminal Failed
                                    // state. Keep ownership visible so the next
                                    // supervisor tick can retry after backoff.
                                    if let Err(state_error) =
                                        state.sessions.mark_reconnecting(host_id)
                                    {
                                        eprintln!(
                                            "failed to retain reconnect ownership for host {host_id:?}: {state_error}"
                                        );
                                        if let Ok(mut schedule) = retry_schedule_for_attempt.lock()
                                        {
                                            schedule.remove(&host_id);
                                        }
                                    } else if let Ok(mut schedule) =
                                        retry_schedule_for_attempt.lock()
                                    {
                                        let attempts = schedule
                                            .get(&host_id)
                                            .map_or(1, |(attempts, _)| attempts.saturating_add(1));
                                        schedule.insert(
                                            host_id,
                                            (
                                                attempts,
                                                std::time::Instant::now()
                                                    + reconnect_backoff(attempts),
                                            ),
                                        );
                                    }
                                } else if let Ok(mut schedule) = retry_schedule_for_attempt.lock() {
                                    schedule.remove(&host_id);
                                }
                            }
                        } else if let Ok(mut schedule) = retry_schedule_for_attempt.lock() {
                            schedule.remove(&host_id);
                        }
                    }
                });
            }
            tokio::time::sleep(std::time::Duration::from_millis(750)).await;
        }
    });
}

pub(crate) fn wake_connection_supervisor(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state
            .reconnect_wake_epoch
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn reconnect_backoff(attempt: u32) -> std::time::Duration {
    let exponent = attempt.saturating_sub(1).min(4);
    std::time::Duration::from_millis(1_200 * (1_u64 << exponent))
}

async fn reconnect_host_inner(
    app: &tauri::AppHandle,
    host_id: HostId,
) -> Result<String, ConnectError> {
    let state = app.state::<AppState>();
    reconnect_once(&state, host_id).await
}

async fn reconnect_once(state: &AppState, host_id: HostId) -> Result<String, ConnectError> {
    let host = state
        .database
        .lock()
        .map_err(|_| ConnectError {
            kind: ConnectErrorKind::Internal,
            detail: AppError::StatePoisoned.to_string(),
        })?
        .get_host(host_id)
        .map_err(|error| ConnectError {
            kind: ConnectErrorKind::Internal,
            detail: error.to_string(),
        })?
        .ok_or_else(|| ConnectError {
            kind: ConnectErrorKind::InvalidConfiguration,
            detail: "host does not exist".to_string(),
        })?;
    if !can_attempt_unattended(&host) {
        return Err(ConnectError {
            kind: ConnectErrorKind::CredentialRequired,
            detail: "this authentication mode requires user interaction".to_string(),
        });
    }
    if !reconnect_is_active(state, host_id)? {
        return Err(ConnectError {
            kind: ConnectErrorKind::Cancelled,
            detail: "reconnect cancelled".to_string(),
        });
    }
    let message = connect_host_inner_with_profile(state, host, None, false).await?;
    if !reconnect_is_active(state, host_id)?
        || state.sessions.state(host_id) != ConnectionState::Ready
    {
        let _ = state.sessions.disconnect(host_id).await;
        return Err(ConnectError {
            kind: ConnectErrorKind::Cancelled,
            detail: "reconnect cancelled".to_string(),
        });
    }
    Ok(message)
}

fn can_attempt_unattended(host: &Host) -> bool {
    match host.auth_mode {
        AuthenticationMode::Password => host.auth_ref.is_some(),
        AuthenticationMode::PublicKey | AuthenticationMode::SshAgent => true,
        AuthenticationMode::KeyboardInteractive => false,
    }
}

fn reconnect_is_active(state: &AppState, host_id: HostId) -> Result<bool, ConnectError> {
    Ok(state
        .reconnecting
        .lock()
        .map_err(|_| ConnectError {
            kind: ConnectErrorKind::Internal,
            detail: AppError::StatePoisoned.to_string(),
        })?
        .contains(&host_id))
}

fn expand_user_path(value: &str) -> std::path::PathBuf {
    let trimmed = value.trim();
    if trimmed == "~" {
        return dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from(trimmed));
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    std::path::PathBuf::from(trimmed)
}

fn resolve_auth_methods(
    state: &AppState,
    mode: AuthenticationMode,
    private_key_path: Option<&str>,
    auth_ref: Option<&kodework_domain::CredentialRef>,
    supplied_secret: Option<kodework_ssh::connection::ZeroizingVec>,
) -> Result<Vec<AuthMethod>, ConnectError> {
    let stored_secret = if supplied_secret.is_none() {
        match auth_ref {
            Some(reference) if crate::secrets::is_managed_reference(reference) => {
                let secret = state
                    .secrets
                    .lock()
                    .map_err(|_| ConnectError {
                        kind: ConnectErrorKind::Internal,
                        detail: AppError::StatePoisoned.to_string(),
                    })?
                    .get(reference)
                    .map_err(|error| ConnectError {
                        kind: ConnectErrorKind::CredentialRequired,
                        detail: format!("credential lookup failed: {error}"),
                    })?;
                if secret.expose().is_empty() {
                    return Err(ConnectError {
                        kind: ConnectErrorKind::CredentialRequired,
                        detail: "stored credential is empty".to_string(),
                    });
                }
                // Move the buffer rather than cloning it: `SecretValue` and the SSH
                // credential type are both `Zeroizing<Vec<u8>>`, so cloning only
                // creates a second plaintext copy of the credential.
                Some(secret.into_bytes())
            }
            Some(reference) => {
                return Err(ConnectError {
                    kind: ConnectErrorKind::InvalidConfiguration,
                    detail: format!(
                        "credential provider {:?} is not supported for SSH authentication",
                        reference.provider
                    ),
                });
            }
            None => None,
        }
    } else {
        None
    };
    let secret = supplied_secret.or(stored_secret);
    match mode {
        AuthenticationMode::Password => {
            Ok(vec![AuthMethod::Password(secret.ok_or_else(|| {
                ConnectError {
                    kind: ConnectErrorKind::CredentialRequired,
                    detail: "password is required".to_string(),
                }
            })?)])
        }
        AuthenticationMode::PublicKey => {
            let key_path = private_key_path
                .filter(|path| !path.trim().is_empty())
                .map(expand_user_path)
                .unwrap_or_else(|| {
                    dirs::home_dir()
                        .map(|home| home.join(".ssh").join("id_ed25519"))
                        .unwrap_or_else(|| std::path::PathBuf::from(".ssh/id_ed25519"))
                });
            if !key_path.is_file() {
                return Err(ConnectError {
                    kind: ConnectErrorKind::InvalidConfiguration,
                    detail: format!("private key does not exist: {}", key_path.display()),
                });
            }
            Ok(vec![AuthMethod::PublicKey {
                key_path,
                passphrase: secret,
            }])
        }
        AuthenticationMode::SshAgent => Ok(vec![AuthMethod::SshAgent]),
        AuthenticationMode::KeyboardInteractive => Ok(vec![AuthMethod::KeyboardInteractive {
            broker: std::sync::Arc::clone(&state.keyboard_interactive),
        }]),
    }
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

/// Pending host-key decisions for the renderer to display.
#[tauri::command]
pub(crate) fn pending_host_key_requests(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Vec<HostKeyRequest> {
    state.host_key.pending_for_owner(host_id)
}

/// User decision for a pending host-key request.
#[tauri::command]
pub(crate) fn answer_host_key(
    state: State<'_, AppState>,
    host_id: HostId,
    request_id: u64,
    decision: String,
) -> bool {
    let decision = match decision.as_str() {
        "trust_once" => HostKeyDecision::TrustOnce,
        "trust_and_save" => HostKeyDecision::TrustAndSave,
        _ => HostKeyDecision::Reject,
    };
    state
        .host_key
        .answer_for_owner(host_id, request_id, decision)
}

#[tauri::command]
pub(crate) fn pending_keyboard_interactive_requests(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<Vec<kodework_ssh::keyboard_interactive::KeyboardInteractiveRequest>, String> {
    Ok(state.keyboard_interactive.pending_for_owner(host_id))
}

#[tauri::command]
pub(crate) fn answer_keyboard_interactive(
    state: State<'_, AppState>,
    host_id: HostId,
    request_id: u64,
    responses: Vec<String>,
) -> Result<bool, String> {
    // IPC may contain a password or OTP even when rejected by these size
    // bounds. Zeroizing owns it until the broker accepts ownership.
    let mut responses = zeroize::Zeroizing::new(responses);
    if responses.len() > 32 || responses.iter().any(|response| response.len() > 4096) {
        return Err("keyboard-interactive response is too large".into());
    }
    Ok(state.keyboard_interactive.answer_for_owner(
        host_id,
        request_id,
        std::mem::take(&mut *responses),
    ))
}

#[cfg(test)]
mod tests {
    use super::reconnect_backoff;
    use kodework_core::session::ConnectErrorKind;

    #[test]
    fn reconnect_does_not_retry_fatal_or_credential_errors() {
        assert!(!ConnectErrorKind::HostKey.retryable());
        assert!(!ConnectErrorKind::Authentication.retryable());
        assert!(!ConnectErrorKind::InvalidConfiguration.retryable());
        assert!(!ConnectErrorKind::Cancelled.retryable());
        assert!(ConnectErrorKind::Timeout.retryable());
        assert!(ConnectErrorKind::Network.retryable());
        assert!(ConnectErrorKind::Tailscale.retryable());
    }

    #[test]
    fn reconnect_backoff_is_bounded_and_monotonic() {
        assert_eq!(
            reconnect_backoff(1),
            std::time::Duration::from_millis(1_200)
        );
        assert_eq!(
            reconnect_backoff(2),
            std::time::Duration::from_millis(2_400)
        );
        assert_eq!(
            reconnect_backoff(5),
            std::time::Duration::from_millis(19_200)
        );
        assert_eq!(
            reconnect_backoff(100),
            std::time::Duration::from_millis(19_200)
        );
    }
}
