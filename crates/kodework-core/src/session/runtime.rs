use super::*;

impl SessionManager {
    /// Bridges the remote herdr control socket to a local loopback port.
    /// The remote socat process is owned by a long-lived SSH exec channel;
    /// closing the local tunnel or transport therefore closes the owner and
    /// cannot leave a detached remote process behind.
    /// Requires socat on the remote (documented; herdr's own --remote
    /// mechanism is the alternative on managed setups).
    pub async fn herdr_bridge(
        &self,
        host_id: HostId,
        local_port: u16,
    ) -> Result<HerdrBridgeInfo, String> {
        let client = self.herdr_client(host_id);
        let Some(socket) = client
            .socket_path()
            .await
            .map_err(|error| error.to_string())?
        else {
            return Err("远程未发现 herdr socket（需 herdr server 正在运行）".to_string());
        };
        if !client
            .has_socat()
            .await
            .map_err(|error| error.to_string())?
        {
            return Err("远程需要 socat 才能桥接 herdr socket（apt install socat）".to_string());
        }
        let socket_path = socket;
        let quoted_socket = shell_quote(&socket_path)?;
        let session = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?;
        let connection = session
            .connection
            .lock()
            .map_err(|_| "connection lock poisoned".to_string())?
            .clone()
            .ok_or_else(|| "not connected".to_string())?;
        let base_port = 28000u16 + u16::try_from(host_id.as_uuid().as_u128() % 2000).unwrap_or(0);
        let generation = self.generation(host_id);
        let occupied = session
            .herdr_bridges
            .lock()
            .map_err(|_| "bridge registry poisoned".to_string())?
            .values()
            .map(|bridge| bridge.remote_port)
            .collect::<std::collections::HashSet<_>>();
        let mut last_error = String::from("no bridge port candidate succeeded");
        for offset in 0..16u16 {
            let remote_port = 28000u16 + ((base_port - 28000 + offset) % 2000);
            if occupied.contains(&remote_port) {
                continue;
            }
            let owner = match connection
                .exec_owned(&format!(
                    "exec socat TCP-LISTEN:{remote_port},bind=127.0.0.1,reuseaddr,fork UNIX-CONNECT:{quoted_socket}"
                ))
                .await
            {
                Ok(owner) => Arc::new(owner),
                Err(error) => {
                    last_error = format!("socat port {remote_port} failed: {error}");
                    continue;
                }
            };
            if let Err(error) = owner.ensure_running(Duration::from_millis(250)).await {
                let _ = owner.close().await;
                last_error = format!("socat port {remote_port} exited during startup: {error}");
                continue;
            }
            let tunnel = match self
                .open_tunnel(host_id, local_port, "127.0.0.1", remote_port)
                .await
            {
                Ok(tunnel) => tunnel,
                Err(error) => {
                    let _ = owner.close().await;
                    last_error = error;
                    continue;
                }
            };
            let bridge_id = BridgeId::new();
            let info = HerdrBridgeInfo {
                bridge_id,
                tunnel: tunnel.clone(),
                remote_socket: socket_path.clone(),
                remote_port,
            };
            session
                .herdr_bridges
                .lock()
                .map_err(|_| "bridge registry poisoned".to_string())?
                .insert(
                    bridge_id,
                    ActiveBridge {
                        owner,
                        tunnel_id: tunnel,
                        remote_port,
                        generation,
                    },
                );
            return Ok(info);
        }
        Err(last_error)
    }

    pub async fn herdr_bridge_stop_by_id(
        &self,
        host_id: HostId,
        bridge_id: BridgeId,
    ) -> Result<(), String> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?;
        let owner = session
            .herdr_bridges
            .lock()
            .map_err(|_| "bridge registry poisoned".to_string())?
            .remove(&bridge_id);
        if let Some(bridge) = owner {
            // A BridgeId is scoped to the transport generation.  The current
            // generation may be newer after reconnect, but stopping an old
            // id remains idempotent and must never affect a new bridge.
            let _bridge_generation = bridge.generation;
            let _ = self.tunnels.close(bridge.tunnel_id.id).await;
            bridge
                .owner
                .close()
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// Detects whether `yazi` is installed on the remote host.
    pub async fn yazi_available(&self, host_id: HostId) -> Result<bool, String> {
        let output = self
            .run_remote(
                host_id,
                "command -v yazi >/dev/null 2>&1 && echo yes || echo no",
            )
            .await?;
        Ok(String::from_utf8_lossy(&output.stdout).contains("yes"))
    }

    /// Launches the yazi terminal file manager in the first live pane.
    pub async fn yazi_attach(&self, host_id: HostId) -> Result<(), String> {
        let pty = self.first_pane_pty(host_id)?;
        pty.write(b"\ryazi\r")
            .await
            .map_err(|error| error.to_string())
    }

    /// Lists remote tmux sessions (empty when tmux is unavailable).
    pub async fn tmux_list(&self, host_id: HostId) -> Result<Vec<TmuxSession>, String> {
        let output = self
            .run_remote(host_id, "tmux ls -F '#{session_name}\t#{session_windows}\t#{session_attached}\t#{session_created}' 2>/dev/null || true")
            .await?;
        let mut sessions = Vec::new();
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let mut fields = line.split('\t');
            let (Some(name), Some(windows), Some(attached), Some(created)) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            sessions.push(TmuxSession {
                name: name.to_string(),
                windows: windows.parse().unwrap_or(0),
                attached: attached.parse().unwrap_or(0),
                created: created.to_string(),
            });
        }
        sessions.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(sessions)
    }

    /// Creates a detached tmux session. Returns `Err` with a user-safe
    /// message when the name is taken or tmux is missing.
    pub async fn tmux_new(&self, host_id: HostId, name: &str) -> Result<(), String> {
        let safe = sanitize_tmux_name(name)?;
        let output = self
            .run_remote(host_id, &format!("tmux new-session -d -s {safe} 2>&1"))
            .await?;
        if output.exit_code == Some(0) {
            return Ok(());
        }
        let message = combined_output(&output);
        if message.contains("already exists") || message.contains("duplicate session") {
            return Err(format!("tmux session '{safe}' already exists"));
        }
        if message.contains("command not found") || message.contains("no such file") {
            return Err("tmux is not installed on the remote host".to_string());
        }
        Err(format!("tmux failed: {}", message.trim()))
    }

    /// Kills a remote tmux session. Missing sessions are treated as
    /// success (idempotent).
    pub async fn tmux_kill(&self, host_id: HostId, name: &str) -> Result<(), String> {
        let safe = sanitize_tmux_name(name)?;
        let output = self
            .run_remote(host_id, &format!("tmux kill-session -t {safe} 2>&1"))
            .await?;
        let message = combined_output(&output);
        if output.exit_code == Some(0) || message.contains("no such session") {
            return Ok(());
        }
        Err(format!("tmux kill failed: {}", message.trim()))
    }

    /// Builds a Herdr CLI client bound to this session. Commands run
    /// over a short-lived exec channel with timeouts and bounded
    /// capture (never through the PTY).
    #[must_use]
    pub fn herdr_client(&self, host_id: HostId) -> HerdrClient {
        HerdrClient::new(
            Box::new(SessionExecutor {
                manager: self.clone(),
                host_id,
            }),
            kodework_herdr::cli::DEFAULT_CLI_TIMEOUT,
        )
    }

    /// Focuses the PTY on the Herdr TUI (idempotent: sends a newline
    /// first so an already-running TUI just refreshes).
    pub async fn herdr_attach(&self, host_id: HostId) -> Result<(), String> {
        let pty = self.first_pane_pty(host_id)?;
        pty.write(b"\rherdr\r")
            .await
            .map_err(|error| error.to_string())
    }
}

/// A remote tmux session as reported by `tmux ls`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TmuxSession {
    pub name: String,
    pub windows: u32,
    pub attached: u32,
    pub created: String,
}

/// Restricts tmux session names to `[A-Za-z0-9_.-]` (1..=64 chars) so
/// they can be safely embedded in a shell command line.
pub fn sanitize_tmux_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err("tmux session name must be 1..=64 characters".to_string());
    }
    if !trimmed
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '-'))
    {
        return Err(
            "tmux session name may only contain letters, digits, '_', '.' and '-'".to_string(),
        );
    }
    Ok(trimmed.to_string())
}

/// Joins stdout and stderr of a command output for message matching
/// (a shell `2>&1` may place error text on either channel).
fn combined_output(output: &CommandOutput) -> String {
    let mut combined = String::from_utf8_lossy(&output.stderr).into_owned();
    if !combined.is_empty() && !output.stdout.is_empty() {
        combined.push(' ');
    }
    combined.push_str(&String::from_utf8_lossy(&output.stdout));
    combined
}
/// Runs herdr CLI commands over a session transport.
struct SessionExecutor {
    manager: SessionManager,
    host_id: HostId,
}

#[async_trait::async_trait]
impl RemoteExecutor for SessionExecutor {
    async fn exec(&self, command: &str, timeout: Duration) -> Result<ExecOutput, HerdrError> {
        let output = self
            .manager
            .run_remote_with_timeout(self.host_id, command, timeout)
            .await
            .map_err(HerdrError::Executor)?;
        Ok(ExecOutput {
            stdout: output.stdout,
            stderr: output.stderr,
            exit_code: output.exit_code.unwrap_or(-1),
        })
    }
}

/// Result of bridging the remote herdr socket to a local port.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HerdrBridgeInfo {
    pub bridge_id: BridgeId,
    pub tunnel: crate::tunnel::TunnelInfo,
    pub remote_socket: String,
    pub remote_port: u16,
}
