#![forbid(unsafe_code)]

//! Connection/session manager: address fallback, generation-guarded event
//! streams, pane routing, and PTY control. Connection state and transport
//! generations are guarded by one authoritative controller; reconnect policy
//! may live above this crate, but it can no longer bypass lifecycle rules.

mod events;
mod execution;
mod run;
mod runtime;
mod state;
mod terminal;
mod transfer;

use events::{pump_events, pump_transfer_events};
pub use runtime::{sanitize_tmux_name, HerdrBridgeInfo, TmuxSession};
pub use state::{ConnectionRuntimeSnapshot, ConnectionStateController, StateTransitionError};

use run::{
    build_action_command, build_remote_run_probe_command, build_run_script, parse_epoch_seconds,
    shell_quote,
};
pub use run::{
    ActionRunError, RemoteRunProbe, RemoteRunProbeRequest, RemoteRunState, RunDisposition,
    RunOutcome,
};

use crate::tunnel::{TunnelInfo, TunnelManager};
use kodework_domain::{
    validate_remote_path, Action, ActionMode, BridgeId, ConnectionState, Host, HostId, RunId,
    TransferDirection, TransferId,
};
use kodework_herdr::cli::{ExecOutput, HerdrClient, RemoteExecutor};
use kodework_herdr::HerdrError;
use kodework_network::CandidateResolver;
use kodework_sftp::backend::{RemoteFileMeta, RusshSftpBackend, SftpBackend};
use kodework_sftp::manager::{TransferEvent, TransferLeaseRegistry, TransferManager};
use kodework_sftp::{TransferRequest, DEFAULT_MAX_CONCURRENCY};
use kodework_ssh::connection::{
    AuthMethod, CommandOutput, ConnectionOptions, JumpSpec, ProxyCommand, SshConnection, SshPty,
};
use kodework_ssh::handler::SessionEvent;
use kodework_ssh::host_key::HostKeyBroker;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

/// Default size of the per-session event stream (bounded; backpressure).
pub const DEFAULT_EVENT_BUFFER: usize = 512;
/// Default connect deadline per candidate address.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Default timeout for one remote command run.
pub const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
/// Default capture cap for one remote command (16 MiB).
pub const DEFAULT_CAPTURE_CAP: usize = 16 * 1024 * 1024;
/// Maximum one-shot PTY input payload accepted from IPC. Large pastes should
/// be chunked by the renderer rather than creating an unbounded allocation in
/// the native command boundary.
pub const MAX_INPUT_BYTES: usize = 4 * 1024 * 1024;
/// Hard ceiling for local PTY panes on one SSH transport. This prevents a
/// renderer loop or malformed IPC caller from exhausting remote MaxSessions
/// and local channel state.
/// Keep the user-requested 20-terminal workflow bounded while leaving a
/// little headroom for future non-interactive channels.
pub const MAX_PANES_PER_HOST: usize = 20;
/// Initial PTY output can arrive between `open_pane` and the renderer's IPC
/// subscription. Keep a small bounded replay window per channel so login
/// banners and the first shell prompt are not lost.
const MAX_PENDING_PANE_BYTES: usize = 256 * 1024;
const MAX_PENDING_PANE_EVENTS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionOutcome {
    Connected { host_id: HostId, generation: u64 },
    Failed { host_id: HostId, reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ConnectErrorKind {
    Network,
    Timeout,
    Tailscale,
    Authentication,
    CredentialRequired,
    HostKey,
    InvalidConfiguration,
    Cancelled,
    Protocol,
    Internal,
}

impl ConnectErrorKind {
    #[must_use]
    pub fn retryable(self) -> bool {
        matches!(self, Self::Network | Self::Timeout | Self::Tailscale)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ConnectError {
    pub kind: ConnectErrorKind,
    pub detail: String,
}

impl ConnectError {
    fn internal(detail: impl Into<String>) -> Self {
        Self {
            kind: ConnectErrorKind::Internal,
            detail: detail.into(),
        }
    }

    fn invalid(detail: impl Into<String>) -> Self {
        Self {
            kind: ConnectErrorKind::InvalidConfiguration,
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.kind, self.detail)
    }
}

impl std::fmt::Display for ConnectErrorKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Network => "network",
            Self::Timeout => "timeout",
            Self::Tailscale => "tailscale",
            Self::Authentication => "authentication",
            Self::CredentialRequired => "credential_required",
            Self::HostKey => "host_key",
            Self::InvalidConfiguration => "invalid_configuration",
            Self::Cancelled => "cancelled",
            Self::Protocol => "protocol",
            Self::Internal => "internal",
        })
    }
}

impl From<kodework_ssh::SshError> for ConnectError {
    fn from(error: kodework_ssh::SshError) -> Self {
        use kodework_ssh::SshError;
        let kind = match &error {
            SshError::Timeout => ConnectErrorKind::Timeout,
            SshError::ConnectionRefused | SshError::Unreachable | SshError::NameResolution(_) => {
                ConnectErrorKind::Network
            }
            SshError::AuthenticationFailed => ConnectErrorKind::Authentication,
            SshError::CredentialRequired(_) => ConnectErrorKind::CredentialRequired,
            SshError::HostKeyChanged
            | SshError::HostKeyRejected
            | SshError::HostKeyDecisionTimeout
            | SshError::HostKeyStoreUnavailable(_) => ConnectErrorKind::HostKey,
            SshError::Cancelled => ConnectErrorKind::Cancelled,
            SshError::InvalidConfiguration(_) | SshError::AuthMethodUnavailable(_) => {
                ConnectErrorKind::InvalidConfiguration
            }
            SshError::Protocol(_) | SshError::MissingExitStatus | SshError::ChannelClosed => {
                ConnectErrorKind::Protocol
            }
            SshError::Io(_) => ConnectErrorKind::Internal,
        };
        Self {
            kind,
            detail: error.to_string(),
        }
    }
}


/// Manages one SSH session per host.
#[derive(Clone)]
pub struct SessionManager {
    host_key: Arc<HostKeyBroker>,
    tunnels: TunnelManager,
    resolver: CandidateResolver,
    sessions: Arc<Mutex<HashMap<HostId, ActiveSession>>>,
    event_buffer: usize,
    connect_timeout: Duration,
    /// Budget for the phases that can wait on a user (host-key decision during
    /// KEX, keyboard-interactive prompts during authentication). `None` keeps
    /// `connect_timeout`, so callers that only shorten the transport timeout
    /// (tests, embedded use) keep their timing.
    interactive_timeout: Option<Duration>,
    transfer_leases: TransferLeaseRegistry,
}

/// A session-event subscription: optional channel filter plus sender.
type EventSubscriber = (Option<u32>, mpsc::Sender<SessionEvent>);

#[derive(Default)]
struct PendingPaneEvents {
    events: VecDeque<SessionEvent>,
    bytes: usize,
}

/// One per-host transfer manager plus its event pump wiring.
struct TransferSlot {
    manager: Arc<TransferManager>,
    subscribers: Arc<Mutex<Vec<mpsc::Sender<TransferEvent>>>>,
    dropped_events: Arc<AtomicU64>,
}

struct ActiveSession {
    controller: Arc<ConnectionStateController>,
    /// Serializes connect/disconnect transitions for one host. Without a
    /// per-host async gate, two IPC callers can reserve the same generation
    /// and race to install different transports.
    connect_guard: Arc<tokio::sync::Mutex<()>>,
    connection: Arc<Mutex<Option<Arc<SshConnection>>>>,
    /// Split panes: pane id -> PTY channel (multiple terminals per
    /// session, e.g. multi-pane layouts without tmux).
    panes: Arc<Mutex<HashMap<u32, Arc<SshPty>>>>,
    next_pane: Arc<AtomicU32>,
    /// Lazily opened SFTP subsystem for this transport generation.
    sftp: Arc<Mutex<Option<Arc<russh_sftp::client::SftpSession>>>>,
    transfers: Arc<Mutex<Option<TransferSlot>>>,
    /// (channel filter, sender): `None` receives everything.
    subscribers: Arc<Mutex<Vec<EventSubscriber>>>,
    /// Bounded output received before a pane-specific renderer subscription.
    pending_events: Arc<Mutex<HashMap<u32, PendingPaneEvents>>>,
    dropped_events: Arc<AtomicU64>,
    herdr_bridges: Arc<Mutex<HashMap<BridgeId, ActiveBridge>>>,
}

struct ActiveBridge {
    owner: Arc<kodework_ssh::connection::SshExec>,
    tunnel_id: crate::tunnel::TunnelInfo,
    remote_port: u16,
    generation: u64,
}

impl Clone for ActiveSession {
    fn clone(&self) -> Self {
        Self {
            controller: Arc::clone(&self.controller),
            connect_guard: Arc::clone(&self.connect_guard),
            connection: Arc::clone(&self.connection),
            panes: Arc::clone(&self.panes),
            next_pane: Arc::clone(&self.next_pane),
            sftp: Arc::clone(&self.sftp),
            transfers: Arc::clone(&self.transfers),
            subscribers: Arc::clone(&self.subscribers),
            pending_events: Arc::clone(&self.pending_events),
            dropped_events: Arc::clone(&self.dropped_events),
            herdr_bridges: Arc::clone(&self.herdr_bridges),
        }
    }
}

impl SessionManager {
    #[must_use]
    pub fn new(
        host_key: Arc<HostKeyBroker>,
        resolver: CandidateResolver,
        event_buffer: usize,
    ) -> Self {
        Self {
            host_key,
            tunnels: TunnelManager::new(),
            resolver,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            event_buffer: event_buffer.max(8),
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            interactive_timeout: None,
            transfer_leases: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Raises the budget for the phases that can wait on a person, without
    /// slowing down DNS/TCP failure detection for an unreachable host. The
    /// desktop app sets this to match the host-key decision window, which is
    /// otherwise unreachable because the connect deadline is shorter.
    pub fn set_interactive_timeout(&mut self, timeout: Duration) {
        self.interactive_timeout = Some(timeout);
    }

    /// Connects to the best candidate address, falling back on network
    /// failures only (auth/host-key failures are fatal).
    pub async fn connect(
        &self,
        host: &Host,
        auth: Vec<AuthMethod>,
    ) -> Result<SessionOutcome, String> {
        // Kept for library compatibility. The desktop command path uses
        // `connect_with_jump_auth` whenever a bastion has its own credential.
        self.connect_with_jump_auth_typed(host, auth, None)
            .await
            .map_err(|error| error.to_string())
    }

    /// Connects with explicitly separate target and jump-host credentials.
    /// `None` is retained only for older library callers that have no jump
    /// credential model yet; the Tauri production path passes `Some(...)` and
    /// therefore never reuses target credentials implicitly.
    pub async fn connect_with_jump_auth(
        &self,
        host: &Host,
        auth: Vec<AuthMethod>,
        jump_auth: Option<Vec<AuthMethod>>,
    ) -> Result<SessionOutcome, String> {
        self.connect_with_jump_auth_typed(host, auth, jump_auth)
            .await
            .map_err(|error| error.to_string())
    }

    /// Typed connection boundary used by native supervision. The compatibility
    /// methods above stringify only at their public legacy boundary; retry and
    /// credential policy never inspect those strings.
    pub async fn connect_with_jump_auth_typed(
        &self,
        host: &Host,
        auth: Vec<AuthMethod>,
        jump_auth: Option<Vec<AuthMethod>>,
    ) -> Result<SessionOutcome, ConnectError> {
        self.ensure_session(host.id);
        let connect_guard = self
            .sessions
            .lock()
            .map_err(|_| ConnectError::internal("session registry poisoned"))?
            .get(&host.id)
            .cloned()
            .ok_or_else(|| ConnectError::internal("session was not created"))?
            .connect_guard;
        let _connect_guard = connect_guard.lock().await;
        self.set_state(host.id, ConnectionState::ResolvingAddress)?;
        let candidates = self.resolver.candidates(host).await;
        if candidates.is_empty() {
            self.set_state(host.id, ConnectionState::Failed)?;
            return Err(ConnectError::invalid("no enabled address candidates"));
        }
        let generation = self.next_generation(host.id);
        // A bastion must never receive the target host's credentials implicitly.
        // The desktop path always resolves jump-specific credentials before
        // calling in; the previous fallback (`jump_auth.unwrap_or_else(|| auth)`)
        // would have disclosed the target password to a third-party hop for any
        // caller that forgot to pass them. Fail closed instead.
        let jump_auth = if host.jump.is_some() {
            match jump_auth {
                Some(explicit) if !explicit.is_empty() => explicit,
                _ => {
                    self.set_state(host.id, ConnectionState::Failed)?;
                    return Err(ConnectError::invalid(
                        "jump host requires its own credentials; target credentials are never reused",
                    ));
                }
            }
        } else {
            // No bastion configured: the candidate loop never reads this.
            Vec::new()
        };

        let mut last_error = ConnectError::internal("no candidate attempted");
        for candidate in candidates {
            self.set_state(host.id, ConnectionState::Connecting)?;
            let mut options = ConnectionOptions::new(
                candidate.address.hostname_or_ip.clone(),
                candidate.address.port,
                host.username.clone(),
                auth.clone(),
                Arc::clone(&self.host_key),
                generation,
            );
            options.logical_host_id = Some(host.id);
            options.ui_owner_host_id = Some(host.id);
            options.connect_timeout = self.connect_timeout;
            options.interactive_timeout = self.interactive_timeout;
            if host.jump.is_none() {
                if let Some(proxy) = candidate.proxy {
                    options.proxy = Some(ProxyCommand {
                        program: std::path::PathBuf::from(proxy.program),
                        args: proxy.args,
                    });
                }
            }
            if let Some(jump) = &host.jump {
                options.jump = Some(JumpSpec {
                    hostname: jump.hostname.clone(),
                    port: jump.port,
                    username: jump.username.clone(),
                    auth: jump_auth.clone(),
                });
            }
            match SshConnection::connect(options).await {
                Ok((connection, events)) => {
                    self.attach(host.id, connection, events, generation)?;
                    self.set_state(host.id, ConnectionState::Ready)?;
                    return Ok(SessionOutcome::Connected {
                        host_id: host.id,
                        generation,
                    });
                }
                Err(error) => {
                    last_error = error.clone().into();
                    if !kodework_ssh::address_fallback_is_retryable(&error) {
                        self.set_state(host.id, ConnectionState::Failed)?;
                        return Err(ConnectError {
                            kind: last_error.kind,
                            detail: format!(
                                "candidate {}: {}",
                                candidate.address.hostname_or_ip, last_error.detail
                            ),
                        });
                    }
                    // Network-class failures continue to the next candidate.
                }
            }
        }
        self.set_state(host.id, ConnectionState::Failed)?;
        Err(ConnectError {
            kind: last_error.kind,
            detail: format!("all candidates failed: {}", last_error.detail),
        })
    }

    /// Subscribes to session events. When `channel` is `Some`, only
    /// events for that SSH channel are delivered (split-pane routing);
    /// `None` subscribes to everything (legacy single-terminal view).
    /// Each filter gets one reliable (backpressured) stream; extra
    /// subscribers for the same filter are best-effort mirrors.
    pub fn subscribe(
        &self,
        host_id: HostId,
        channel: Option<u32>,
    ) -> Option<mpsc::Receiver<SessionEvent>> {
        let session = self.sessions.lock().ok()?.get(&host_id).cloned()?;
        // Lock order matches `pump_events`: subscribers, then pending. This
        // makes replay draining atomic with live registration, so an event
        // cannot fall into the gap between those operations.
        let mut subscribers = session.subscribers.lock().ok()?;
        let mut pending = session.pending_events.lock().ok()?;
        let replay = channel
            .and_then(|channel| pending.remove(&channel))
            .map(|entry| entry.events)
            .unwrap_or_default();
        let (tx, rx) = mpsc::channel(self.event_buffer.max(replay.len() + 8));
        for event in replay {
            if tx.try_send(event).is_err() {
                session.dropped_events.fetch_add(1, Ordering::SeqCst);
            }
        }
        subscribers.push((channel, tx));
        Some(rx)
    }

    #[must_use]
    pub fn state(&self, host_id: HostId) -> ConnectionState {
        let Some(session) = self
            .sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(&host_id).cloned())
        else {
            return ConnectionState::Disconnected;
        };
        session.controller.state()
    }

    #[must_use]
    pub fn runtime_snapshot(&self, host_id: HostId) -> ConnectionRuntimeSnapshot {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(&host_id).cloned())
            .map(|session| session.controller.snapshot())
            .unwrap_or(ConnectionRuntimeSnapshot {
                state: ConnectionState::Disconnected,
                generation: 0,
            })
    }

    /// Marks a transport as waiting for fresh user input. The native
    /// supervisor uses this instead of retrying a credential failure forever.
    pub fn mark_waiting_for_credential(&self, host_id: HostId) -> Result<(), ConnectError> {
        self.set_state(host_id, ConnectionState::WaitingForCredential)
    }

    /// Keeps a transient network failure under native supervisor ownership so
    /// the next supervisor tick can make another bounded attempt. This is
    /// intentionally separate from `WaitingForCredential` and `Failed`.
    pub fn mark_reconnecting(&self, host_id: HostId) -> Result<(), ConnectError> {
        self.set_state(host_id, ConnectionState::Reconnecting)
    }

    #[must_use]
    pub fn generation(&self, host_id: HostId) -> u64 {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| {
                sessions
                    .get(&host_id)
                    .map(|session| session.controller.generation())
            })
            .unwrap_or(0)
    }

    /// Opens an SSH local port forward to `remote_host:remote_port`.
    /// `local_port` 0 picks a free loopback port.
    pub async fn open_tunnel(
        &self,
        host_id: HostId,
        local_port: u16,
        remote_host: &str,
        remote_port: u16,
    ) -> Result<TunnelInfo, String> {
        let connection = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?
            .connection
            .lock()
            .map_err(|_| "connection lock poisoned".to_string())?
            .clone()
            .ok_or_else(|| "not connected".to_string())?;
        self.tunnels
            .open(connection, host_id, local_port, remote_host, remote_port)
            .await
    }

    /// Cancels a tunnel (idempotent).
    pub async fn close_tunnel(&self, tunnel_id: kodework_domain::TunnelId) -> Result<(), String> {
        self.tunnels.close(tunnel_id).await
    }

    /// Lists all tunnels with live connection counts.
    #[must_use]
    pub fn list_tunnels(&self) -> Vec<TunnelInfo> {
        self.tunnels.list()
    }

    /// Requests a graceful disconnect. Remote tmux/Herdr sessions survive.
    pub async fn disconnect(&self, host_id: HostId) -> Result<(), String> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?;
        let _connect_guard = session.connect_guard.lock().await;
        // This transport stops being "current" the moment an explicit teardown
        // begins. Without bumping the generation the old event pump keeps
        // matching: it would repopulate pending_events after the clears below
        // (they could then be replayed into a later subscriber) and its
        // Disconnected event would flip the state back to Reconnecting, making
        // a deliberate disconnect look like an unexpected drop to the
        // supervisor.
        let _ = session.controller.reserve_generation();
        let connection = session
            .connection
            .lock()
            .map_err(|_| "connection lock poisoned".to_string())?
            .take();
        let disconnect_result = if let Some(connection) = connection {
            connection.disconnect().await.map_err(|e| e.to_string())
        } else {
            Ok(())
        };
        // Explicit disconnect is a full local teardown.  Keeping old PTY,
        // SFTP, transfer and subscriber handles here would retain the old
        // transport and let a later reconnect route events into stale UI.
        session
            .panes
            .lock()
            .map_err(|_| "panes lock poisoned".to_string())?
            .clear();
        *session
            .sftp
            .lock()
            .map_err(|_| "sftp lock poisoned".to_string())? = None;
        if let Some(slot) = session
            .transfers
            .lock()
            .map_err(|_| "transfers lock poisoned".to_string())?
            .take()
        {
            slot.manager.event_pump_stopped();
        }
        let bridges = session
            .herdr_bridges
            .lock()
            .map_err(|_| "bridge registry poisoned".to_string())?
            .drain()
            .map(|(_, bridge)| bridge.owner)
            .collect::<Vec<_>>();
        for owner in bridges {
            let _ = owner.close().await;
        }
        session
            .subscribers
            .lock()
            .map_err(|_| "subscribers lock poisoned".to_string())?
            .clear();
        session
            .pending_events
            .lock()
            .map_err(|_| "pending events lock poisoned".to_string())?
            .clear();
        self.tunnels.close_all_for_host(host_id).await;
        self.set_state(host_id, ConnectionState::Disconnected)
            .map_err(|error| error.to_string())?;
        disconnect_result
    }

    /// Reconnect state is owned by the desktop supervisor. The core keeps no
    /// credential material; the supervisor resolves secrets on each attempt.
    #[must_use]
    pub fn dropped_events(&self, host_id: HostId) -> u64 {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| {
                sessions
                    .get(&host_id)
                    .map(|session| session.dropped_events.load(Ordering::SeqCst))
            })
            .unwrap_or(0)
    }

    /// Next connection generation: increments per (re)connect so stale',
    /// output from an older transport can be rejected.
    fn next_generation(&self, host_id: HostId) -> u64 {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(&host_id).cloned())
            .map(|session| session.controller.reserve_generation())
            .unwrap_or(1)
    }

    fn ensure_session(&self, host_id: HostId) {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        sessions.entry(host_id).or_insert_with(|| ActiveSession {
            controller: Arc::new(ConnectionStateController::new()),
            connect_guard: Arc::new(tokio::sync::Mutex::new(())),
            connection: Arc::new(Mutex::new(None)),
            panes: Arc::new(Mutex::new(HashMap::new())),
            next_pane: Arc::new(AtomicU32::new(0)),
            sftp: Arc::new(Mutex::new(None)),
            transfers: Arc::new(Mutex::new(None)),
            subscribers: Arc::new(Mutex::new(Vec::new())),
            pending_events: Arc::new(Mutex::new(HashMap::new())),
            dropped_events: Arc::new(AtomicU64::new(0)),
            herdr_bridges: Arc::new(Mutex::new(HashMap::new())),
        });
    }

    fn attach(
        &self,
        host_id: HostId,
        connection: SshConnection,
        events: mpsc::Receiver<SessionEvent>,
        generation: u64,
    ) -> Result<(), ConnectError> {
        let session = self
            .sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&host_id)
            .cloned()
            // `ensure_session` runs first, so this is unreachable in practice;
            // it returns an error rather than aborting because the workspace
            // denies panics and "cannot happen" is not a guarantee.
            .ok_or_else(|| {
                ConnectError::internal("session registry entry missing during attach")
            })?;
        session
            .controller
            .install_generation(generation)
            .map_err(|error| ConnectError::internal(error.to_string()))?;
        *session
            .connection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Arc::new(connection));
        // A new transport invalidates any SFTP subsystem from the old one.
        *session
            .sftp
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        session
            .panes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        session
            .pending_events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        // Tunnels from the old transport are useless; close them.
        let manager = self.tunnels.clone();
        tokio::spawn(async move { manager.close_all_for_host(host_id).await });
        let bridges = session
            .herdr_bridges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .drain()
            .map(|(_, bridge)| bridge.owner)
            .collect::<Vec<_>>();
        tokio::spawn(async move {
            for owner in bridges {
                let _ = owner.close().await;
            }
        });
        *session
            .transfers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        let session_for_pump = Arc::new(session);
        tokio::spawn(async move {
            pump_events(session_for_pump, events, generation).await;
        });
        Ok(())
    }

    fn set_state(&self, host_id: HostId, state: ConnectionState) -> Result<(), ConnectError> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| ConnectError::internal("session registry poisoned"))?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| ConnectError::internal("session was not created"))?;
        session
            .controller
            .transition(state)
            .map_err(|error| ConnectError::internal(error.to_string()))
    }
}

#[cfg(test)]
mod transport_state_tests {
    use super::*;

    #[tokio::test]
    async fn stale_generation_events_are_dropped_before_replay() {
        let (event_tx, event_rx) = mpsc::channel(2);
        let (subscriber_tx, mut subscriber_rx) = mpsc::channel(2);
        let controller = Arc::new(ConnectionStateController::new());
        controller
            .install_generation(2)
            .unwrap_or_else(|_| unreachable!());
        controller
            .transition(ConnectionState::ResolvingAddress)
            .unwrap_or_else(|_| unreachable!());
        controller
            .transition(ConnectionState::Connecting)
            .unwrap_or_else(|_| unreachable!());
        controller
            .transition(ConnectionState::VerifyingHostKey)
            .unwrap_or_else(|_| unreachable!());
        controller
            .transition(ConnectionState::Authenticating)
            .unwrap_or_else(|_| unreachable!());
        controller
            .transition(ConnectionState::Ready)
            .unwrap_or_else(|_| unreachable!());
        let session = Arc::new(ActiveSession {
            controller,
            connect_guard: Arc::new(tokio::sync::Mutex::new(())),
            connection: Arc::new(Mutex::new(None::<Arc<SshConnection>>)),
            panes: Arc::new(Mutex::new(HashMap::new())),
            next_pane: Arc::new(AtomicU32::new(0)),
            sftp: Arc::new(Mutex::new(None::<Arc<russh_sftp::client::SftpSession>>)),
            transfers: Arc::new(Mutex::new(None::<TransferSlot>)),
            subscribers: Arc::new(Mutex::new(vec![(None, subscriber_tx)])),
            pending_events: Arc::new(Mutex::new(HashMap::new())),
            dropped_events: Arc::new(AtomicU64::new(0)),
            herdr_bridges: Arc::new(Mutex::new(HashMap::new())),
        });

        event_tx
            .send(SessionEvent::Data {
                channel: 7,
                bytes: b"stale transport output".to_vec(),
            })
            .await
            .unwrap_or_else(|error| unreachable!("send stale event: {error}"));
        drop(event_tx);
        pump_events(session.clone(), event_rx, 1).await;

        assert!(subscriber_rx.try_recv().is_err());
        assert!(session
            .pending_events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_empty());
    }

    #[test]
    fn controller_rejects_invalid_and_stale_transitions() {
        let controller = ConnectionStateController::new();
        assert!(matches!(
            controller.transition(ConnectionState::Ready),
            Err(StateTransitionError::Invalid {
                from: ConnectionState::Disconnected,
                to: ConnectionState::Ready
            })
        ));
        let generation = controller.reserve_generation();
        assert_eq!(generation, 1);
        assert!(matches!(
            controller.transition_for_generation(0, ConnectionState::ResolvingAddress),
            Err(StateTransitionError::StaleGeneration {
                expected: 0,
                actual: 1
            })
        ));
        controller
            .transition_for_generation(generation, ConnectionState::ResolvingAddress)
            .unwrap_or_else(|_| unreachable!());
        controller
            .transition_for_generation(generation, ConnectionState::Connecting)
            .unwrap_or_else(|_| unreachable!());
        controller
            .transition_for_generation(generation, ConnectionState::VerifyingHostKey)
            .unwrap_or_else(|_| unreachable!());
        controller
            .transition_for_generation(generation, ConnectionState::Authenticating)
            .unwrap_or_else(|_| unreachable!());
        controller
            .transition_for_generation(generation, ConnectionState::Ready)
            .unwrap_or_else(|_| unreachable!());
        assert!(matches!(
            controller.transition_for_generation(0, ConnectionState::Reconnecting),
            Err(StateTransitionError::StaleGeneration { .. })
        ));
        assert_eq!(controller.state(), ConnectionState::Ready);
    }

    #[test]
    fn current_transport_loss_moves_to_reconnecting_only_once() {
        let controller = ConnectionStateController::new();
        let generation = controller.reserve_generation();
        for state in [
            ConnectionState::ResolvingAddress,
            ConnectionState::Connecting,
            ConnectionState::VerifyingHostKey,
            ConnectionState::Authenticating,
            ConnectionState::Ready,
        ] {
            controller
                .transition_for_generation(generation, state)
                .unwrap_or_else(|_| unreachable!());
        }
        controller
            .transition_for_generation(generation, ConnectionState::Reconnecting)
            .unwrap_or_else(|_| unreachable!());
        assert_eq!(controller.state(), ConnectionState::Reconnecting);
        assert!(matches!(
            controller.transition_for_generation(generation - 1, ConnectionState::Ready),
            Err(StateTransitionError::StaleGeneration { .. })
        ));
    }
}
