#![forbid(unsafe_code)]

use super::connect::connect_host_inner_with_profile;
use crate::{AppError, AppState};
use kodework_core::session::{ConnectError, ConnectErrorKind};
use kodework_domain::{AuthenticationMode, ConnectionState, Host, HostId};
use tauri::Manager;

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
