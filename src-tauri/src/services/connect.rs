#![forbid(unsafe_code)]

use super::credentials::resolve_auth_methods;
use crate::{AppError, AppState};
use kodework_core::session::{ConnectError, ConnectErrorKind};
use kodework_domain::{validate_host, Host, TailscaleMode};
use kodework_secrets::SecretStore;

pub(crate) async fn connect_host_inner_with_profile(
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
