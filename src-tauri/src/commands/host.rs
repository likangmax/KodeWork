#![forbid(unsafe_code)]

use crate::{AppError, AppState};
use kodework_domain::{validate_host, AuthenticationMode, Host, HostId};
use kodework_secrets::SecretStore;
use tauri::State;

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
