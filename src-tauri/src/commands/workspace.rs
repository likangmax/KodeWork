#![forbid(unsafe_code)]

use crate::{AppError, AppState};
use kodework_domain::{classify_danger, validate_action, validate_project, HostId};
use tauri::State;

/// Lists all command snippets.
#[tauri::command]
pub(crate) fn snippet_list(
    state: State<'_, AppState>,
) -> Result<Vec<kodework_domain::Snippet>, String> {
    use kodework_storage::repositories::SnippetRepository;
    let db = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?;
    SnippetRepository::new(db.connection())
        .list_all()
        .map_err(|error| error.to_string())
}

/// Creates or updates a snippet.
#[tauri::command]
pub(crate) fn snippet_save(
    state: State<'_, AppState>,
    snippet: kodework_domain::Snippet,
) -> Result<(), String> {
    use kodework_storage::repositories::SnippetRepository;
    if snippet.name.trim().is_empty() || snippet.text.is_empty() {
        return Err("片段名称与内容不能为空".to_string());
    }
    let db = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?;
    SnippetRepository::new(db.connection())
        .upsert(&snippet)
        .map_err(|error| error.to_string())
}

/// Deletes a snippet.
#[tauri::command]
pub(crate) fn snippet_delete(
    state: State<'_, AppState>,
    snippet_id: kodework_domain::SnippetId,
) -> Result<bool, String> {
    use kodework_storage::repositories::SnippetRepository;
    let db = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?;
    SnippetRepository::new(db.connection())
        .delete(snippet_id)
        .map_err(|error| error.to_string())
}

// ---------- Workspace controls (projects / actions / runs) ----------

#[tauri::command]
pub(crate) fn project_list(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<Vec<kodework_domain::Project>, String> {
    use kodework_storage::repositories::ProjectRepository;
    let db = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?;
    ProjectRepository::new(db.connection())
        .list_by_host(host_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn project_save(
    state: State<'_, AppState>,
    project: kodework_domain::Project,
) -> Result<(), String> {
    use kodework_storage::repositories::ProjectRepository;
    validate_project(&project).map_err(|error| error.to_string())?;
    let db = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?;
    let repository = ProjectRepository::new(db.connection());
    if db
        .get_host(project.host_id)
        .map_err(|error| error.to_string())?
        .is_none()
    {
        return Err("project host does not exist".to_string());
    }
    if let Some(existing) = repository
        .get(project.id)
        .map_err(|error| error.to_string())?
    {
        if existing.host_id != project.host_id {
            return Err("project cannot be moved to another host".to_string());
        }
    }
    repository
        .upsert(&project)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn project_delete(
    state: State<'_, AppState>,
    project_id: kodework_domain::ProjectId,
) -> Result<bool, String> {
    use kodework_storage::repositories::ProjectRepository;
    let db = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?;
    ProjectRepository::new(db.connection())
        .delete(project_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn action_list(
    state: State<'_, AppState>,
    project_id: kodework_domain::ProjectId,
) -> Result<Vec<kodework_domain::Action>, String> {
    use kodework_storage::repositories::ActionRepository;
    let db = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?;
    let mut actions = ActionRepository::new(db.connection())
        .list_by_project(project_id)
        .map_err(|error| error.to_string())?;
    // Older databases may contain a renderer-supplied danger label from
    // before server-side classification was enforced. Recompute it before
    // rendering so the confirmation dialog matches the backend decision.
    for action in &mut actions {
        action.danger_level = classify_danger(&action.command);
    }
    Ok(actions)
}

#[tauri::command]
pub(crate) fn action_save(
    state: State<'_, AppState>,
    mut action: kodework_domain::Action,
) -> Result<(), String> {
    use kodework_storage::repositories::ActionRepository;
    validate_action(&action).map_err(|error| error.to_string())?;
    if action.mode != kodework_domain::ActionMode::Quick {
        // Only Quick has a locally observable exec deadline. Do not retain a
        // stale timeout on Interactive/Background actions where it would
        // falsely suggest enforcement.
        action.timeout_ms = None;
    }
    // Danger classification is a server-side decision; never trust the
    // renderer-declared level (it gates the confirmation dialog).
    action.danger_level = classify_danger(&action.command);
    let db = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?;
    let projects = kodework_storage::repositories::ProjectRepository::new(db.connection());
    if projects
        .get(action.project_id)
        .map_err(|error| error.to_string())?
        .is_none()
    {
        return Err("action project does not exist".to_string());
    }
    let actions = ActionRepository::new(db.connection());
    if let Some(existing) = actions.get(action.id).map_err(|error| error.to_string())? {
        if existing.project_id != action.project_id {
            return Err("action cannot be moved to another project".to_string());
        }
    }
    actions.upsert(&action).map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn action_delete(
    state: State<'_, AppState>,
    action_id: kodework_domain::ActionId,
) -> Result<bool, String> {
    use kodework_storage::repositories::ActionRepository;
    let db = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?;
    ActionRepository::new(db.connection())
        .delete(action_id)
        .map_err(|error| error.to_string())
}

/// Runs an action. `confirmed` is checked server-side for dangerous
/// actions so the UI cannot bypass it.
#[tauri::command]
pub(crate) async fn run_action(
    state: State<'_, AppState>,
    host_id: HostId,
    action: kodework_domain::Action,
    confirmed: bool,
) -> Result<kodework_core::session::RunOutcome, String> {
    use kodework_domain::{Run, RunId, RunStatus};
    use kodework_storage::repositories::{ActionRepository, ProjectRepository, RunRepository};
    use std::time::{SystemTime, UNIX_EPOCH};

    // The database is authoritative. Never execute a renderer-supplied
    // command merely because it reuses the id of a saved action.
    let action = {
        let db = state
            .database
            .lock()
            .map_err(|_| AppError::StatePoisoned.to_string())?;
        let stored = ActionRepository::new(db.connection())
            .get(action.id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "action does not exist".to_string())?;
        let project = ProjectRepository::new(db.connection())
            .get(stored.project_id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "action project does not exist".to_string())?;
        if project.host_id != host_id {
            return Err("action does not belong to the selected host".to_string());
        }
        stored
    };
    validate_action(&action).map_err(|error| error.to_string())?;
    if kodework_core::action_requires_confirmation(&action) && !confirmed {
        return Err("该动作需要确认后才能运行".to_string());
    }

    // An interactive command has no native exit boundary: the PTY shell owns
    // its eventual status and may run indefinitely. Persisting it as a
    // terminal Run would create a misleading permanent Unknown row, so only
    // Quick and Background actions enter Run History.
    if action.mode == kodework_domain::ActionMode::Interactive {
        return state
            .sessions
            .run_action_with_id(host_id, &action, confirmed, None)
            .await
            .map_err(|error| error.to_string());
    }

    let started_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_millis() as u64;
    let run = Run {
        id: RunId::new(),
        action_id: Some(action.id),
        host_id,
        project_id: Some(action.project_id),
        action_name: action.name.clone(),
        command_snapshot: action.command.clone(),
        mode: action.mode,
        cwd_snapshot: action.cwd.clone(),
        // Persistence precedes dispatch so a desktop crash cannot erase the
        // user's intent. It is not Running until remote evidence exists.
        status: RunStatus::Queued,
        started_at_ms: Some(started_at_ms),
        finished_at_ms: None,
        exit_code: None,
        remote_session_ref: None,
        stdout_preview: String::new(),
        stderr_preview: String::new(),
        output_bytes: 0,
        last_reconciled_at_ms: None,
    };
    {
        let db = state
            .database
            .lock()
            .map_err(|_| AppError::StatePoisoned.to_string())?;
        RunRepository::new(db.connection())
            .create(&run)
            .map_err(|error| error.to_string())?;
    }

    let outcome = state
        .sessions
        .run_action_with_id(host_id, &action, confirmed, Some(run.id))
        .await;
    let finished_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_millis() as u64;
    let (
        status,
        exit_code,
        finished_at_ms,
        remote_ref,
        output_bytes,
        stdout_preview,
        stderr_preview,
    ) = match &outcome {
        Ok(value) => match value.disposition {
            kodework_core::session::RunDisposition::BackgroundStarted => (
                RunStatus::Running,
                None,
                None,
                value.remote_session_ref.as_deref(),
                value.output_bytes,
                value.stdout_preview.as_str(),
                value.stderr_preview.as_str(),
            ),
            kodework_core::session::RunDisposition::Completed => {
                // A channel can close after the remote accepted the command
                // but before SSH delivered an exit status. That is not proof
                // of failure; keep the result explicitly unknowable so a
                // later reconciliation can provide authoritative evidence.
                let status = completed_run_status(value.exit_code);
                (
                    status,
                    value.exit_code,
                    (value.exit_code.is_some()).then_some(finished_at_ms),
                    value.remote_session_ref.as_deref(),
                    value.output_bytes,
                    value.stdout_preview.as_str(),
                    value.stderr_preview.as_str(),
                )
            }
            kodework_core::session::RunDisposition::InteractiveDispatched => (
                RunStatus::Unknown,
                None,
                Some(finished_at_ms),
                None,
                0,
                value.stdout_preview.as_str(),
                value.stderr_preview.as_str(),
            ),
        },
        Err(error)
            if matches!(
                action.mode,
                kodework_domain::ActionMode::Quick | kodework_domain::ActionMode::Background
            ) && error.was_dispatched() =>
        {
            (
                // Any transport error after dispatch is ambiguous: a
                // remote process may still be running, and a lost channel is
                // not evidence of a non-zero exit. Keep it reconcilable
                // rather than manufacturing Failed/TimedOut.
                RunStatus::Unknown,
                None,
                None,
                None,
                0,
                "",
                if error.is_timeout() {
                    "等待远端结果超时；远端进程可能仍在运行。"
                } else {
                    "远端结果未知；连接在完成状态返回前中断，稍后可重试对账。"
                },
            )
        }
        Err(error) => (
            // The exec request was never handed to the transport, or the
            // server explicitly rejected it. This is a genuine start failure,
            // not Unknown.
            RunStatus::Failed,
            None,
            Some(finished_at_ms),
            None,
            0,
            "",
            error.message(),
        ),
    };
    let db = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?;
    RunRepository::new(db.connection())
        .finish(
            run.id,
            status,
            exit_code,
            finished_at_ms,
            remote_ref,
            output_bytes,
            stdout_preview,
            stderr_preview,
            None,
        )
        .map_err(|error| error.to_string())?;
    outcome.map_err(|error| error.to_string())
}

fn completed_run_status(exit_code: Option<i32>) -> kodework_domain::RunStatus {
    match exit_code {
        Some(0) => kodework_domain::RunStatus::Succeeded,
        Some(_) => kodework_domain::RunStatus::Failed,
        None => kodework_domain::RunStatus::Unknown,
    }
}

/// Lists persisted Action runs for the Activity surface with a bounded page.
#[tauri::command]
pub(crate) fn run_list(
    state: State<'_, AppState>,
    host_id: Option<HostId>,
    action_id: Option<kodework_domain::ActionId>,
    limit: Option<u32>,
) -> Result<Vec<kodework_domain::Run>, String> {
    use kodework_storage::repositories::{ActionRepository, ProjectRepository, RunRepository};
    let limit = usize::try_from(limit.unwrap_or(50).clamp(1, 500)).unwrap_or(50);
    let db = state
        .database
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?;
    let repository = RunRepository::new(db.connection());
    match (host_id, action_id) {
        (Some(host_id), Some(id)) => {
            let action = ActionRepository::new(db.connection())
                .get(id)
                .map_err(|error| error.to_string())?
                .ok_or_else(|| "action does not exist".to_string())?;
            let project = ProjectRepository::new(db.connection())
                .get(action.project_id)
                .map_err(|error| error.to_string())?
                .ok_or_else(|| "action project does not exist".to_string())?;
            if project.host_id != host_id {
                return Err("action does not belong to the selected host".to_string());
            }
            repository.list_by_action(id, limit)
        }
        (None, Some(id)) => repository.list_by_action(id, limit),
        (Some(host_id), None) => repository.list_recent_by_host(host_id, limit),
        (None, None) => repository.list_recent(limit),
    }
    .map_err(|error| error.to_string())
}

/// Reconcile persisted Quick/Background runs against the remote source of
/// truth. This is intentionally explicit and bounded so a reconnect cannot
/// spawn an unbounded number of SSH probes.
#[tauri::command]
pub(crate) async fn run_reconcile(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<usize, String> {
    use kodework_storage::repositories::RunRepository;
    use std::time::{SystemTime, UNIX_EPOCH};

    let acquired = state
        .reconciling
        .lock()
        .map_err(|_| AppError::StatePoisoned.to_string())?
        .insert(host_id);
    if !acquired {
        // Renderer tab changes can request the same reconciliation several
        // times in quick succession. The first pass owns the host; later
        // calls are harmless no-ops rather than duplicate SSH probe batches.
        return Ok(0);
    }
    let _guard = ReconcileGuard {
        hosts: state.reconciling.clone(),
        host_id,
    };

    let runs = {
        let db = state
            .database
            .lock()
            .map_err(|_| AppError::StatePoisoned.to_string())?;
        RunRepository::new(db.connection())
            .list_reconcilable_by_host(host_id, 100)
            .map_err(|error| error.to_string())?
    };
    // Probe bounded batches rather than opening one SSH exec channel per run.
    // A network/probe failure leaves that batch untouched; it is not business
    // evidence that any remote command stopped.
    let mut completed_probes = Vec::with_capacity(runs.len());
    for batch in runs.chunks(32) {
        let requests = batch
            .iter()
            .map(|run| kodework_core::session::RemoteRunProbeRequest {
                run_id: run.id,
                mode: run.mode,
            })
            .collect::<Vec<_>>();
        let probes = match state
            .sessions
            .reconcile_remote_runs(host_id, &requests)
            .await
        {
            Ok(probes) => probes,
            Err(_) => continue,
        };
        for probe in probes {
            if let Some(run) = batch.iter().find(|run| run.id == probe.run_id) {
                completed_probes.push((run.clone(), probe.state));
            }
        }
    }

    let (reconciled, cleanup) = {
        let mut reconciled = 0usize;
        let mut cleanup = Vec::new();
        let db = state
            .database
            .lock()
            .map_err(|_| AppError::StatePoisoned.to_string())?;
        let repository = RunRepository::new(db.connection());
        let mut updates = Vec::with_capacity(completed_probes.len());
        for (run, remote) in completed_probes {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_millis() as u64;
            let (status, exit_code, finished) =
                reconciled_run_fields(remote, run.started_at_ms, now);
            updates.push(kodework_storage::repositories::RunReconciliationUpdate {
                id: run.id,
                status,
                exit_code,
                finished_at_ms: finished,
                remote_session_ref: run.remote_session_ref.clone(),
                output_bytes: run.output_bytes,
                reconciled_at_ms: now,
            });
            if matches!(
                remote,
                kodework_core::session::RemoteRunState::Completed { .. }
            ) {
                cleanup.push(run.id);
            }
            reconciled += 1;
        }
        repository
            .finish_batch(&updates)
            .map_err(|error| error.to_string())?;
        (reconciled, cleanup)
    };
    // Local storage is durable now; remote cleanup is strictly best effort and
    // cannot invalidate or roll back a terminal local result.
    for run_id in cleanup {
        let _ = state
            .sessions
            .cleanup_remote_run_metadata(host_id, run_id)
            .await;
    }
    Ok(reconciled)
}

struct ReconcileGuard {
    hosts: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<HostId>>>,
    host_id: HostId,
}

impl Drop for ReconcileGuard {
    fn drop(&mut self) {
        if let Ok(mut hosts) = self.hosts.lock() {
            hosts.remove(&self.host_id);
        }
    }
}

fn reconciled_run_fields(
    remote: kodework_core::session::RemoteRunState,
    local_started_at_ms: Option<u64>,
    observed_at_ms: u64,
) -> (kodework_domain::RunStatus, Option<i32>, Option<u64>) {
    use kodework_core::session::RemoteRunState;
    use kodework_domain::RunStatus;

    match remote {
        RemoteRunState::Running => (RunStatus::Running, None, None),
        RemoteRunState::Completed {
            exit_code,
            started_at_ms,
            finished_at_ms,
        } => (
            if exit_code == 0 {
                RunStatus::Succeeded
            } else {
                RunStatus::Failed
            },
            Some(exit_code),
            Some(match (local_started_at_ms, started_at_ms, finished_at_ms) {
                (Some(local_start), Some(remote_start), Some(remote_finish))
                    if remote_finish >= remote_start =>
                {
                    local_start.saturating_add(remote_finish.saturating_sub(remote_start))
                }
                // Without a local anchor, keep the UI timeline on the local
                // observation clock rather than mixing in a remote epoch.
                _ => observed_at_ms,
            }),
        ),
        // Unknown means that the remote source of truth is temporarily
        // unavailable; it remains reconcilable and must not look finished.
        RemoteRunState::Unknown => (RunStatus::Unknown, None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::{completed_run_status, reconciled_run_fields};
    use kodework_core::session::RemoteRunState;
    use kodework_domain::RunStatus;

    #[test]
    fn unknown_reconciliation_keeps_run_open_for_later_evidence() {
        assert_eq!(
            reconciled_run_fields(RemoteRunState::Unknown, Some(1_000), 123),
            (RunStatus::Unknown, None, None)
        );
        assert_eq!(
            reconciled_run_fields(
                RemoteRunState::Completed {
                    exit_code: 0,
                    started_at_ms: Some(1_000),
                    finished_at_ms: Some(2_000),
                },
                Some(1_000),
                123,
            ),
            (RunStatus::Succeeded, Some(0), Some(2_000))
        );
        assert_eq!(
            reconciled_run_fields(
                RemoteRunState::Completed {
                    exit_code: 17,
                    started_at_ms: None,
                    finished_at_ms: None,
                },
                Some(1_000),
                123,
            ),
            (RunStatus::Failed, Some(17), Some(123))
        );
    }

    #[test]
    fn reconciliation_anchors_remote_duration_to_local_start() {
        assert_eq!(
            reconciled_run_fields(
                RemoteRunState::Completed {
                    exit_code: 0,
                    started_at_ms: Some(5_000_000),
                    finished_at_ms: Some(5_010_000),
                },
                Some(1_000_000),
                9_999_999,
            ),
            (RunStatus::Succeeded, Some(0), Some(1_010_000))
        );
    }

    #[test]
    fn missing_exit_status_is_unknown_after_dispatch() {
        assert_eq!(completed_run_status(None), RunStatus::Unknown);
        assert_eq!(completed_run_status(Some(0)), RunStatus::Succeeded);
        assert_eq!(completed_run_status(Some(23)), RunStatus::Failed);
    }
}
