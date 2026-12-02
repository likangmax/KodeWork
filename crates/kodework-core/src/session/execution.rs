use super::*;

impl SessionManager {
    /// Runs one command to completion on the session transport and
    /// returns its bounded output. The exec channel is drained by the
    /// SSH layer, so neither the russh buffer nor this API can stall;
    /// the command times out and the channel is dropped on cancellation.
    pub async fn run_remote(
        &self,
        host_id: HostId,
        command: &str,
    ) -> Result<CommandOutput, String> {
        self.run_remote_with_timeout(host_id, command, DEFAULT_COMMAND_TIMEOUT)
            .await
    }

    /// Like [`SessionManager::run_remote`] with a caller-chosen
    /// deadline.
    pub async fn run_remote_with_timeout(
        &self,
        host_id: HostId,
        command: &str,
        timeout: Duration,
    ) -> Result<CommandOutput, String> {
        self.run_remote_with_timeout_tracked(host_id, command, timeout)
            .await
            .map_err(|error| error.to_string())
    }

    async fn run_remote_with_timeout_tracked(
        &self,
        host_id: HostId,
        command: &str,
        timeout: Duration,
    ) -> Result<CommandOutput, ActionRunError> {
        let connection = self
            .sessions
            .lock()
            .map_err(|_| ActionRunError::before_dispatch("session registry poisoned"))?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| ActionRunError::before_dispatch("no session for host"))?
            .connection
            .lock()
            .map_err(|_| ActionRunError::before_dispatch("connection lock poisoned"))?
            .clone()
            .ok_or_else(|| ActionRunError::before_dispatch("not connected"))?;
        connection
            .run_command_tracked(command, timeout, DEFAULT_CAPTURE_CAP)
            .await
            .map_err(ActionRunError::from_command)
    }

    /// Runs an action: Quick/Background execute over an exec channel
    /// with bounded capture; Interactive sends the command into pane 0
    /// (the user drives it from the terminal). Dangerous actions must
    /// be confirmed first; the check happens here, not in the UI.
    pub async fn run_action(
        &self,
        host_id: HostId,
        action: &Action,
        confirmed: bool,
    ) -> Result<RunOutcome, ActionRunError> {
        self.run_action_with_id(host_id, action, confirmed, None)
            .await
    }

    /// Runs an action with a caller-owned RunId. Persisted background runs use
    /// the same identity in SQLite, tmux and remote completion metadata.
    pub async fn run_action_with_id(
        &self,
        host_id: HostId,
        action: &Action,
        confirmed: bool,
        run_id: Option<kodework_domain::RunId>,
    ) -> Result<RunOutcome, ActionRunError> {
        // Recompute the danger level server-side: the renderer-declared
        // field is only a hint and must never gate confirmation.
        let requires_confirmation = crate::action_requires_confirmation(action);
        if requires_confirmation && !confirmed {
            return Err(ActionRunError::before_dispatch("该动作需要确认后才能运行"));
        }
        let command = build_action_command(action).map_err(ActionRunError::before_dispatch)?;
        match action.mode {
            ActionMode::Interactive => {
                let pty = self.first_pane_pty(host_id)?;
                let mut line = command;
                line.push('\r');
                pty.write(line.as_bytes())
                    .await
                    .map_err(|error| ActionRunError::before_dispatch(error.to_string()))?;
                Ok(RunOutcome {
                    disposition: RunDisposition::InteractiveDispatched,
                    exit_code: None,
                    stdout_preview: "interactive: 命令已发送到终端".to_string(),
                    stderr_preview: String::new(),
                    output_bytes: 0,
                    remote_session_ref: None,
                })
            }
            ActionMode::Quick => {
                let timeout = action
                    .timeout_ms
                    .map(Duration::from_millis)
                    .unwrap_or(DEFAULT_COMMAND_TIMEOUT);
                // Quick runs use the same atomic remote lifecycle markers as
                // background runs. The wrapper stays in the foreground so
                // normal quick commands still return captured output, while
                // a client timeout leaves enough evidence for reconciliation.
                // Library callers may execute a non-persisted Quick action.
                // Still give its remote lifecycle marker a unique identity so
                // concurrent calls cannot overwrite the nil/default run
                // directory used by older implementations.
                let run_id = match run_id {
                    Some(run_id) => run_id,
                    None => kodework_domain::RunId::new(),
                };
                let run_key = run_id.as_uuid().simple().to_string();
                let run_script = build_run_script(&command, &run_key)?;
                let output = self
                    .run_remote_with_timeout_tracked(host_id, &run_script, timeout)
                    .await?;
                let preview = |bytes: &[u8]| -> String {
                    let text = String::from_utf8_lossy(bytes);
                    let trimmed: String = text.trim().chars().take(400).collect();
                    trimmed
                };
                Ok(RunOutcome {
                    disposition: RunDisposition::Completed,
                    exit_code: output.exit_code,
                    stdout_preview: preview(&output.stdout),
                    stderr_preview: preview(&output.stderr),
                    output_bytes: (output.stdout.len() + output.stderr.len()) as u64,
                    remote_session_ref: Some(format!("metadata:{run_key}")),
                })
            }
            ActionMode::Background => {
                // A background action must survive UI/SSH disconnects. Run it
                // inside a detached tmux session and return the external
                // session name in the bounded preview for observability.
                let run_id = match run_id {
                    Some(run_id) => run_id,
                    None => kodework_domain::RunId::new(),
                };
                let session_name = format!("kodework-run-{}", run_id.as_uuid().simple());
                let run_key = run_id.as_uuid().simple().to_string();
                let run_script = build_run_script(&command, &run_key)?;
                let tmux_command = format!(
                    "tmux new-session -d -s {} -- sh -lc {}",
                    session_name,
                    shell_quote(&run_script)?
                );
                let output = self
                    .run_remote_with_timeout_tracked(
                        host_id,
                        &tmux_command,
                        DEFAULT_COMMAND_TIMEOUT,
                    )
                    .await?;
                if output.exit_code != Some(0) {
                    return Ok(RunOutcome {
                        disposition: RunDisposition::Completed,
                        exit_code: output.exit_code,
                        stdout_preview: String::from_utf8_lossy(&output.stdout).trim().to_string(),
                        stderr_preview: String::from_utf8_lossy(&output.stderr).trim().to_string(),
                        output_bytes: (output.stdout.len() + output.stderr.len()) as u64,
                        remote_session_ref: None,
                    });
                }
                Ok(RunOutcome {
                    disposition: RunDisposition::BackgroundStarted,
                    // tmux accepted the launcher; the user command has not
                    // finished yet. The caller must reconcile it later.
                    exit_code: None,
                    stdout_preview: format!("background tmux session: {session_name}"),
                    stderr_preview: String::new(),
                    output_bytes: 0,
                    remote_session_ref: Some(format!("tmux:{session_name}")),
                })
            }
        }
    }

    /// Reconciles one persisted Quick/Background run using authoritative
    /// remote metadata. Missing metadata is deliberately reported as Unknown.
    pub async fn reconcile_remote_run(
        &self,
        host_id: HostId,
        run_id: RunId,
        mode: ActionMode,
    ) -> Result<RemoteRunState, String> {
        let request = RemoteRunProbeRequest { run_id, mode };
        self.reconcile_remote_runs(host_id, std::slice::from_ref(&request))
            .await?
            .into_iter()
            .next()
            .map(|probe| probe.state)
            .ok_or_else(|| "remote run probe returned no result".to_string())
    }

    /// Probes a bounded batch of persisted runs in one SSH exec.  Run ids are
    /// UUID hex strings validated before interpolation, and the mode controls
    /// the only authoritative live signal: Background requires its owned tmux
    /// session; Quick never treats a started marker as proof of liveness.
    pub async fn reconcile_remote_runs(
        &self,
        host_id: HostId,
        requests: &[RemoteRunProbeRequest],
    ) -> Result<Vec<RemoteRunProbe>, String> {
        if requests.is_empty() {
            return Ok(Vec::new());
        }
        let command = build_remote_run_probe_command(requests)?;
        let output = self.run_remote(host_id, &command).await?;
        let mut parsed = std::collections::HashMap::new();
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let mut fields = line.split('\t');
            let Some(id) = fields.next() else { continue };
            let Some(request) = requests
                .iter()
                .find(|request| request.run_id.as_uuid().simple().to_string() == id)
            else {
                continue;
            };
            let state = match fields.next() {
                Some("completed") => fields
                    .next()
                    .and_then(|value| value.parse::<i32>().ok())
                    .map(|exit_code| RemoteRunState::Completed {
                        exit_code,
                        started_at_ms: parse_epoch_seconds(fields.next()),
                        finished_at_ms: parse_epoch_seconds(fields.next()),
                    })
                    .unwrap_or(RemoteRunState::Unknown),
                Some("running") if request.mode == ActionMode::Background => {
                    RemoteRunState::Running
                }
                _ => RemoteRunState::Unknown,
            };
            parsed.insert(request.run_id, state);
        }
        Ok(requests
            .iter()
            .map(|request| RemoteRunProbe {
                run_id: request.run_id,
                state: parsed
                    .get(&request.run_id)
                    .copied()
                    .unwrap_or(RemoteRunState::Unknown),
            })
            .collect())
    }

    /// Best-effort cleanup after local durable persistence.  A cleanup error
    /// is intentionally ignored by callers: local run history is authoritative
    /// and must not be rolled back because remote metadata is unavailable.
    pub async fn cleanup_remote_run_metadata(
        &self,
        host_id: HostId,
        run_id: RunId,
    ) -> Result<(), String> {
        let id = run_id.as_uuid().simple().to_string();
        if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("remote run id is not a safe UUID token".to_string());
        }
        let command = format!("base=\"$HOME/.cache/kodework/runs/{id}\"; rm -rf -- \"$base\"");
        self.run_remote(host_id, &command).await.map(|_| ())
    }
}
