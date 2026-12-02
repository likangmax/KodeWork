#![forbid(unsafe_code)]

use crate::{AppError, AppState};
use kodework_core::session::{ConnectError, ConnectErrorKind};
use kodework_domain::AuthenticationMode;
use kodework_secrets::SecretStore;
use kodework_ssh::connection::AuthMethod;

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

pub(super) fn resolve_auth_methods(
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
