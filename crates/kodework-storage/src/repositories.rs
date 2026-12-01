#![forbid(unsafe_code)]

//! Repositories for project-scoped and session-scoped records. All tables
//! store metadata only; credential material never appears here.

use crate::StorageError;

macro_rules! id_to_blob {
    ($id:expr) => {
        $id.as_uuid().as_bytes().to_vec()
    };
}

macro_rules! blob_to_id {
    ($row:expr, $index:expr, $ty:ty) => {{
        let bytes: Vec<u8> = $row.get($index)?;
        let uuid = Uuid::from_slice(&bytes).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                $index,
                rusqlite::types::Type::Blob,
                Box::new(error),
            )
        })?;
        <$ty>::from_uuid(uuid)
    }};
}

fn json_from<T: serde::Serialize>(value: &T) -> Result<String, StorageError> {
    Ok(serde_json::to_string(value)?)
}

/// SQLite stores signed 64-bit integers, so rusqlite deliberately refuses to
/// map `u64` directly: a value above `i64::MAX` cannot round-trip. Domain
/// timestamps and byte counters are `u64`, and this wrapper is the single
/// conversion point for them. It fails the query instead of wrapping or
/// saturating, so a corrupt row can never masquerade as a plausible count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SqlU64(u64);

impl rusqlite::ToSql for SqlU64 {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        let value = i64::try_from(self.0)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        Ok(rusqlite::types::ToSqlOutput::from(value))
    }
}

impl rusqlite::types::FromSql for SqlU64 {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        let signed = i64::column_result(value)?;
        u64::try_from(signed)
            .map(SqlU64)
            .map_err(|error| rusqlite::types::FromSqlError::Other(Box::new(error)))
    }
}

/// Read a `u64` column that was written through [`SqlU64`].
fn u64_column(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    row.get::<_, SqlU64>(index).map(|value| value.0)
}

/// Read a nullable `u64` column that was written through [`SqlU64`].
fn optional_u64_column(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Option<u64>> {
    Ok(row.get::<_, Option<SqlU64>>(index)?.map(|value| value.0))
}

mod actions;
mod projects;
mod runs;
mod sessions;
mod snippets;
mod transfers;
mod tunnels;

pub use actions::ActionRepository;
pub use projects::ProjectRepository;
pub use runs::{RunReconciliationUpdate, RunRepository};
pub use sessions::SessionRepository;
pub use snippets::SnippetRepository;
pub use transfers::TransferRepository;
pub use tunnels::TunnelRepository;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{now_millis, Database};
    use kodework_domain::{
        Action, ActionId, HostId, Project, ProjectId, Run, RunId, RunStatus, Session, SessionId,
        SessionState, Snippet, SnippetId, Transfer, TransferId, TransferStatus, Tunnel, TunnelId,
    };
    use kodework_domain::{
        ActionMode, ConfirmationPolicy, DangerLevel, RuntimeKind, TransferDirection,
    };

    fn database() -> Database {
        Database::open_in_memory().unwrap_or_else(|error| unreachable!("db: {error}"))
    }

    fn seed_host(db: &Database) -> HostId {
        let host = kodework_domain::Host {
            id: HostId::new(),
            label: "test-host".into(),
            username: "tester".into(),
            port: 22,
            auth_ref: None,
            auth_mode: kodework_domain::AuthenticationMode::Password,
            private_key_path: None,
            default_remote_path: "/".into(),
            jump: None,
            addresses: Vec::new(),
            tailscale: None,
            default_runtime: RuntimeKind::Tmux,
        };
        db.upsert_host(&host).unwrap_or_else(|error| {
            unreachable!("host seed failed: {error:?}");
        });
        host.id
    }

    #[test]
    fn project_action_run_round_trip() {
        let db = database();
        let projects = ProjectRepository::new(db.connection());
        let project = Project {
            id: ProjectId::new(),
            host_id: seed_host(&db),
            name: "main".into(),
            remote_cwd: "~/code/main".into(),
            preferred_runtime: RuntimeKind::Herdr,
        };
        projects.upsert(&project).unwrap_or_else(|error| {
            unreachable!("project upsert failed: {error:?}");
        });
        let loaded = projects
            .get(project.id)
            .unwrap_or_else(|error| unreachable!("get: {error}"))
            .unwrap_or_else(|| unreachable!("project must exist"));
        assert_eq!(loaded, project);
        assert_eq!(
            projects
                .list_by_host(project.host_id)
                .map(|items| items.len())
                .ok(),
            Some(1)
        );

        let actions = ActionRepository::new(db.connection());
        let action = Action {
            id: ActionId::new(),
            project_id: project.id,
            name: "test".into(),
            command: "cargo test".into(),
            mode: ActionMode::Quick,
            cwd: None,
            timeout_ms: Some(30_000),
            danger_level: DangerLevel::Safe,
            confirmation: ConfirmationPolicy::Never,
            env: std::collections::BTreeMap::new(),
        };
        assert!(actions.upsert(&action).is_ok());
        let loaded_action = actions
            .get(action.id)
            .unwrap_or_else(|error| unreachable!("get action: {error}"))
            .unwrap_or_else(|| unreachable!("action must exist"));
        assert_eq!(loaded_action, action);

        let runs = RunRepository::new(db.connection());
        let run = Run {
            id: RunId::new(),
            action_id: Some(action.id),
            host_id: project.host_id,
            project_id: Some(project.id),
            action_name: action.name.clone(),
            command_snapshot: action.command.clone(),
            mode: action.mode,
            cwd_snapshot: action.cwd.clone(),
            status: RunStatus::Running,
            started_at_ms: Some(now_millis() as u64),
            finished_at_ms: None,
            exit_code: None,
            remote_session_ref: None,
            stdout_preview: "secret-from-remote-output".into(),
            stderr_preview: "another-secret".into(),
            output_bytes: 0,
            last_reconciled_at_ms: None,
        };
        assert!(runs.create(&run).is_ok());
        let background_run = Run {
            id: RunId::new(),
            action_id: None,
            host_id: project.host_id,
            project_id: Some(project.id),
            action_name: action.name.clone(),
            command_snapshot: action.command.clone(),
            mode: ActionMode::Background,
            cwd_snapshot: action.cwd.clone(),
            status: RunStatus::Running,
            started_at_ms: Some(now_millis() as u64),
            finished_at_ms: None,
            exit_code: None,
            remote_session_ref: Some("tmux:kodework-run-background".into()),
            stdout_preview: String::new(),
            stderr_preview: String::new(),
            output_bytes: 0,
            last_reconciled_at_ms: None,
        };
        assert!(runs.create(&background_run).is_ok());
        let orphan_quick = Run {
            id: RunId::new(),
            action_id: None,
            host_id: project.host_id,
            project_id: Some(project.id),
            action_name: action.name.clone(),
            command_snapshot: action.command.clone(),
            mode: ActionMode::Quick,
            cwd_snapshot: action.cwd.clone(),
            status: RunStatus::Running,
            started_at_ms: Some(now_millis() as u64),
            finished_at_ms: None,
            exit_code: None,
            remote_session_ref: None,
            stdout_preview: String::new(),
            stderr_preview: String::new(),
            output_bytes: 0,
            last_reconciled_at_ms: None,
        };
        assert!(runs.create(&orphan_quick).is_ok());
        assert!(runs
            .finish(
                run.id,
                RunStatus::Succeeded,
                Some(0),
                Some(1),
                Some("tmux:kodework-run-test"),
                4096,
                "ok",
                "",
                Some(now_millis() as u64),
            )
            .is_ok());
        assert_eq!(runs.recover_orphaned_quick_runs().ok(), Some(1));
        assert_eq!(
            runs.get(run.id).ok().flatten().map(|value| value.status),
            Some(RunStatus::Succeeded)
        );
        assert_eq!(
            runs.get(orphan_quick.id)
                .ok()
                .flatten()
                .map(|value| value.status),
            Some(RunStatus::Unknown)
        );
        assert_eq!(
            runs.get(background_run.id)
                .ok()
                .flatten()
                .map(|value| value.status),
            Some(RunStatus::Running)
        );
        let runs = runs
            .list_by_action(action.id, 10)
            .unwrap_or_else(|error| unreachable!("list runs: {error}"));
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].status, RunStatus::Succeeded);
        assert_eq!(runs[0].exit_code, Some(0));
        assert_eq!(
            runs[0].remote_session_ref.as_deref(),
            Some("tmux:kodework-run-test")
        );
        assert_eq!(runs[0].output_bytes, 4096);
        assert_eq!(
            runs[0].stdout_preview, "",
            "run output previews must never be persisted"
        );
        assert_eq!(runs[0].stderr_preview, "");
        assert_eq!(
            RunRepository::new(db.connection())
                .list_recent_by_host(project.host_id, 10)
                .unwrap_or_else(|error| unreachable!("list host runs: {error}"))
                .len(),
            3
        );

        assert!(actions.delete(action.id).ok() == Some(true));
        assert!(projects.delete(project.id).ok() == Some(true));
        assert!(matches!(
            RunRepository::new(db.connection()).finish(
                run.id,
                RunStatus::Running,
                None,
                None,
                None,
                0,
                "",
                "",
                None,
            ),
            Err(StorageError::InvalidRunTransition(
                RunStatus::Succeeded,
                RunStatus::Running
            ))
        ));
    }

    /// SQLite integers are signed, so a `u64` above `i64::MAX` has no faithful
    /// representation. The write must fail loudly: silently wrapping would turn
    /// an implausible byte count into a plausible one and corrupt history.
    #[test]
    fn byte_counters_above_i64_max_are_rejected_instead_of_wrapping() {
        let db = database();
        let host_id = seed_host(&db);
        let transfers = TransferRepository::new(db.connection());
        let transfer = Transfer {
            id: TransferId::new(),
            host_id,
            local_path: "C:/tmp/overflow.bin".into(),
            remote_path: "~/overflow.bin".into(),
            direction: TransferDirection::Upload,
            total_bytes: Some(u64::MAX),
            transferred_bytes: 0,
            status: TransferStatus::Queued,
        };
        assert!(
            transfers.create(&transfer).is_err(),
            "a byte count that cannot round-trip must not be stored"
        );
        assert_eq!(
            transfers
                .list_by_host(host_id)
                .map(|rows| rows.len())
                .unwrap_or_else(|error| unreachable!("list transfers: {error}")),
            0,
            "the rejected insert must not leave a partial row behind"
        );
    }

    /// Values that fit in `i64` must survive the signed round-trip exactly,
    /// including the boundary value itself.
    #[test]
    fn byte_counters_at_i64_max_round_trip_exactly() {
        let db = database();
        let host_id = seed_host(&db);
        let transfers = TransferRepository::new(db.connection());
        let boundary = i64::MAX as u64;
        let transfer = Transfer {
            id: TransferId::new(),
            host_id,
            local_path: "C:/tmp/boundary.bin".into(),
            remote_path: "~/boundary.bin".into(),
            direction: TransferDirection::Download,
            total_bytes: Some(boundary),
            transferred_bytes: boundary,
            status: TransferStatus::Transferring,
        };
        transfers
            .create(&transfer)
            .unwrap_or_else(|error| unreachable!("boundary create failed: {error:?}"));
        let rows = transfers
            .list_by_host(host_id)
            .unwrap_or_else(|error| unreachable!("list transfers: {error}"));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].total_bytes, Some(boundary));
        assert_eq!(rows[0].transferred_bytes, boundary);
    }

    #[test]
    fn session_transfer_tunnel_snippet_round_trip() {
        let db = database();
        let host_id = seed_host(&db);

        let sessions = SessionRepository::new(db.connection());
        let session = Session {
            id: SessionId::new(),
            host_id,
            project_id: None,
            runtime: RuntimeKind::Tmux,
            external_ref: Some("tmux:0".into()),
            state: SessionState::Attached,
        };
        sessions.create(&session).unwrap_or_else(|error| {
            unreachable!("session create failed: {error:?}");
        });
        assert!(sessions
            .update_state(session.id, SessionState::Suspended)
            .is_ok());
        let loaded = sessions
            .get(session.id)
            .unwrap_or_else(|error| unreachable!("get session: {error}"))
            .unwrap_or_else(|| unreachable!("session must exist"));
        assert_eq!(loaded.state, SessionState::Suspended);
        assert_eq!(loaded.external_ref.as_deref(), Some("tmux:0"));

        let transfers = TransferRepository::new(db.connection());
        let transfer = Transfer {
            id: TransferId::new(),
            host_id,
            local_path: "C:/tmp/a.bin".into(),
            remote_path: "~/a.bin".into(),
            direction: TransferDirection::Upload,
            total_bytes: Some(1024),
            transferred_bytes: 512,
            status: TransferStatus::Transferring,
        };
        assert!(transfers.create(&transfer).is_ok());
        assert!(transfers
            .update_progress(transfer.id, 1024, TransferStatus::Completed)
            .is_ok());
        let transfers = transfers
            .list_by_host(host_id)
            .unwrap_or_else(|error| unreachable!("list transfers: {error}"));
        assert_eq!(transfers.len(), 1);
        assert_eq!(transfers[0].status, TransferStatus::Completed);
        assert_eq!(transfers[0].transferred_bytes, 1024);

        let tunnel_repo = TunnelRepository::new(db.connection());
        let tunnel = Tunnel {
            id: TunnelId::new(),
            host_id,
            remote_host: "127.0.0.1".into(),
            remote_port: 3000,
            local_port: 54321,
        };
        assert!(tunnel_repo.create(&tunnel).is_ok());
        let tunnels = tunnel_repo
            .list_by_host(host_id)
            .unwrap_or_else(|error| unreachable!("list tunnels: {error}"));
        assert_eq!(tunnels.len(), 1);
        assert!(tunnel_repo.delete(tunnel.id).ok() == Some(true));

        // Snippets reference a real project row.
        let project_repo = ProjectRepository::new(db.connection());
        let project_id = ProjectId::new();
        project_repo
            .upsert(&Project {
                id: project_id,
                host_id,
                name: "snippets".into(),
                remote_cwd: "~/code".into(),
                preferred_runtime: RuntimeKind::Tmux,
            })
            .unwrap_or_else(|error| unreachable!("project seed failed: {error:?}"));
        let snippet_repo = SnippetRepository::new(db.connection());
        let snippet = Snippet {
            id: SnippetId::new(),
            name: "status".into(),
            text: "git status".into(),
            sort_order: 0,
        };
        assert!(snippet_repo.upsert(&snippet).is_ok());
        let snippets = snippet_repo
            .list_all()
            .unwrap_or_else(|error| unreachable!("list snippets: {error}"));
        assert_eq!(snippets.len(), 1);
        assert_eq!(snippets[0].name, "status");
        assert!(snippet_repo.delete(snippet.id).ok() == Some(true));
    }
}
