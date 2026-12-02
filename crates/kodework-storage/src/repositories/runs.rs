use super::{json_from, optional_u64_column, u64_column, SqlU64};
use crate::StorageError;
use kodework_domain::{ActionId, HostId, ProjectId, Run, RunId, RunStatus};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

/// Runs: durable lifecycle records for actions.
///
/// Command output is intentionally ephemeral. The native command may return a
/// bounded preview to the active renderer, but this repository never writes
/// stdout/stderr previews to SQLite because remote output can contain secrets.
pub struct RunRepository<'a> {
    connection: &'a Connection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReconciliationUpdate {
    pub id: RunId,
    pub status: RunStatus,
    pub exit_code: Option<i32>,
    pub finished_at_ms: Option<u64>,
    pub remote_session_ref: Option<String>,
    pub output_bytes: u64,
    pub reconciled_at_ms: u64,
}

impl<'a> RunRepository<'a> {
    #[must_use]
    pub fn new(connection: &'a Connection) -> Self {
        Self { connection }
    }

    pub fn create(&self, run: &Run) -> Result<(), StorageError> {
        self.connection.execute(
            "INSERT INTO runs (id, action_id, host_id, project_id, action_name, command_snapshot, mode, cwd_snapshot, status, started_at_ms, finished_at_ms, exit_code, remote_session_ref, stdout_preview, stderr_preview, output_bytes, last_reconciled_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                id_to_blob!(run.id),
                run.action_id.map(|id| id_to_blob!(id)),
                id_to_blob!(run.host_id),
                run.project_id.map(|id| id_to_blob!(id)),
                run.action_name,
                run.command_snapshot,
                json_from(&run.mode)?,
                run.cwd_snapshot,
                json_from(&run.status)?,
                run.started_at_ms.map(SqlU64),
                run.finished_at_ms.map(SqlU64),
                run.exit_code,
                run.remote_session_ref,
                "",
                "",
                SqlU64(run.output_bytes),
                run.last_reconciled_at_ms.map(SqlU64),
            ],
        )?;
        Ok(())
    }

    pub fn get(&self, id: RunId) -> Result<Option<Run>, StorageError> {
        self.connection
            .query_row(
                "SELECT id, action_id, host_id, project_id, action_name, command_snapshot, mode, cwd_snapshot, status, started_at_ms, finished_at_ms, exit_code, remote_session_ref, stdout_preview, stderr_preview, output_bytes, last_reconciled_at_ms FROM runs WHERE id = ?1",
                params![id_to_blob!(id)],
                read_run,
            )
            .optional()
            .map_err(StorageError::from)
    }

    pub fn list_reconcilable_by_host(
        &self,
        host_id: HostId,
        limit: usize,
    ) -> Result<Vec<Run>, StorageError> {
        let statuses = [
            json_from(&RunStatus::Queued)?,
            json_from(&RunStatus::Running)?,
            json_from(&RunStatus::Unknown)?,
        ];
        let mut statement = self.connection.prepare(
            "SELECT id, action_id, host_id, project_id, action_name, command_snapshot, mode, cwd_snapshot, status, started_at_ms, finished_at_ms, exit_code, remote_session_ref, stdout_preview, stderr_preview, output_bytes, last_reconciled_at_ms FROM runs WHERE host_id = ?1 AND mode IN (?2, ?3) AND status IN (?4, ?5, ?6) ORDER BY COALESCE(started_at_ms, 0) DESC LIMIT ?7",
        )?;
        let rows = statement.query_map(
            params![
                id_to_blob!(host_id),
                json_from(&kodework_domain::ActionMode::Quick)?,
                json_from(&kodework_domain::ActionMode::Background)?,
                statuses[0],
                statuses[1],
                statuses[2],
                limit.min(500) as i64
            ],
            read_run,
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn count_by_host(&self, host_id: HostId) -> Result<usize, StorageError> {
        let count: i64 = self.connection.query_row(
            "SELECT COUNT(*) FROM runs WHERE host_id = ?1",
            params![id_to_blob!(host_id)],
            |row| row.get(0),
        )?;
        usize::try_from(count).map_err(|_| StorageError::InvalidRunCount(count))
    }

    pub fn update_status(
        &self,
        id: RunId,
        status: RunStatus,
        exit_code: Option<i32>,
        finished_at_ms: Option<u64>,
    ) -> Result<(), StorageError> {
        let current = self.current_status(id)?;
        if !kodework_domain::run_transition(current, status) {
            return Err(StorageError::InvalidRunTransition(current, status));
        }
        self.connection.execute(
            "UPDATE runs SET status = ?1, exit_code = ?2, finished_at_ms = ?3 WHERE id = ?4",
            params![
                json_from(&status)?,
                exit_code,
                finished_at_ms.map(SqlU64),
                id_to_blob!(id)
            ],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn finish(
        &self,
        id: RunId,
        status: RunStatus,
        exit_code: Option<i32>,
        finished_at_ms: Option<u64>,
        remote_session_ref: Option<&str>,
        output_bytes: u64,
        _stdout_preview: &str,
        _stderr_preview: &str,
        reconciled_at_ms: Option<u64>,
    ) -> Result<(), StorageError> {
        let current = self.current_status(id)?;
        if !kodework_domain::run_transition(current, status) {
            return Err(StorageError::InvalidRunTransition(current, status));
        }
        self.connection.execute(
            "UPDATE runs SET status = ?1, exit_code = ?2, finished_at_ms = ?3, remote_session_ref = ?4, output_bytes = ?5, stdout_preview = ?6, stderr_preview = ?7, last_reconciled_at_ms = ?8 WHERE id = ?9",
            params![
                json_from(&status)?,
                exit_code,
                finished_at_ms.map(SqlU64),
                remote_session_ref,
                SqlU64(output_bytes),
                "",
                "",
                reconciled_at_ms.map(SqlU64),
                id_to_blob!(id)
            ],
        )?;
        Ok(())
    }

    /// Applies a bounded reconciliation batch atomically. A malformed or
    /// invalid transition rolls back the entire batch, so a partial probe
    /// cannot leave history internally inconsistent.
    pub fn finish_batch(&self, updates: &[RunReconciliationUpdate]) -> Result<(), StorageError> {
        if updates.is_empty() {
            return Ok(());
        }
        let transaction = self.connection.unchecked_transaction()?;
        for update in updates {
            let raw = transaction
                .query_row(
                    "SELECT status FROM runs WHERE id = ?1",
                    params![id_to_blob!(update.id)],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .ok_or(StorageError::RunNotFound(update.id))?;
            let current: RunStatus = serde_json::from_str(&raw)?;
            if !kodework_domain::run_transition(current, update.status) {
                return Err(StorageError::InvalidRunTransition(current, update.status));
            }
            transaction.execute(
                "UPDATE runs SET status = ?1, exit_code = ?2, finished_at_ms = ?3, remote_session_ref = ?4, output_bytes = ?5, stdout_preview = ?6, stderr_preview = ?7, last_reconciled_at_ms = ?8 WHERE id = ?9",
                params![
                    json_from(&update.status)?,
                    update.exit_code,
                    update.finished_at_ms.map(SqlU64),
                    update.remote_session_ref,
                    SqlU64(update.output_bytes),
                    "",
                    "",
                    SqlU64(update.reconciled_at_ms),
                    id_to_blob!(update.id)
                ],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Marks Quick runs left active by a previous desktop process as Unknown.
    /// A client crash cannot prove whether dispatch reached the server, and
    /// Quick runs now leave remote lifecycle markers for later reconciliation.
    pub fn recover_orphaned_quick_runs(&self) -> Result<usize, StorageError> {
        let quick = json_from(&kodework_domain::ActionMode::Quick)?;
        let queued = json_from(&RunStatus::Queued)?;
        let running = json_from(&RunStatus::Running)?;
        let unknown = json_from(&RunStatus::Unknown)?;
        let changed = self.connection.execute(
            "UPDATE runs SET status = ?1, finished_at_ms = NULL WHERE mode = ?2 AND status IN (?3, ?4)",
            params![unknown, quick, queued, running],
        )?;
        Ok(changed)
    }

    fn current_status(&self, id: RunId) -> Result<RunStatus, StorageError> {
        let raw = self
            .connection
            .query_row(
                "SELECT status FROM runs WHERE id = ?1",
                params![id_to_blob!(id)],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .ok_or(StorageError::RunNotFound(id))?;
        serde_json::from_str(&raw).map_err(StorageError::Serialization)
    }

    pub fn list_by_action(
        &self,
        action_id: ActionId,
        limit: usize,
    ) -> Result<Vec<Run>, StorageError> {
        let mut statement = self.connection.prepare(
            "SELECT id, action_id, host_id, project_id, action_name, command_snapshot, mode, cwd_snapshot, status, started_at_ms, finished_at_ms, exit_code, remote_session_ref, stdout_preview, stderr_preview, output_bytes, last_reconciled_at_ms
             FROM runs WHERE action_id = ?1 ORDER BY started_at_ms DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![id_to_blob!(action_id), limit as i64], read_run)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Returns the newest runs across all actions with a bounded result set.
    pub fn list_recent(&self, limit: usize) -> Result<Vec<Run>, StorageError> {
        let limit = limit.min(500);
        let mut statement = self.connection.prepare(
            "SELECT id, action_id, host_id, project_id, action_name, command_snapshot, mode, cwd_snapshot, status, started_at_ms, finished_at_ms, exit_code, remote_session_ref, stdout_preview, stderr_preview, output_bytes, last_reconciled_at_ms
             FROM runs ORDER BY COALESCE(started_at_ms, 0) DESC LIMIT ?1",
        )?;
        let rows = statement.query_map(params![limit as i64], read_run)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Returns the newest runs belonging to projects on one host. Activity
    /// views are host-scoped; a global query would leak unrelated workspace
    /// history into the selected Host's UI.
    pub fn list_recent_by_host(
        &self,
        host_id: HostId,
        limit: usize,
    ) -> Result<Vec<Run>, StorageError> {
        let limit = limit.min(500);
        let mut statement = self.connection.prepare(
            "SELECT runs.id, runs.action_id, runs.host_id, runs.project_id, runs.action_name,
                    runs.command_snapshot, runs.mode, runs.cwd_snapshot, runs.status,
                    runs.started_at_ms, runs.finished_at_ms, runs.exit_code,
                    runs.remote_session_ref, runs.stdout_preview, runs.stderr_preview,
                    runs.output_bytes, runs.last_reconciled_at_ms
             FROM runs
             WHERE runs.host_id = ?1
             ORDER BY COALESCE(runs.started_at_ms, 0) DESC
             LIMIT ?2",
        )?;
        let rows = statement.query_map(params![id_to_blob!(host_id), limit as i64], read_run)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

fn read_run(row: &rusqlite::Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        id: blob_to_id!(row, 0, RunId),
        action_id: row
            .get::<_, Option<Vec<u8>>>(1)?
            .map(|value| uuid_from_blob(value).map(ActionId::from_uuid))
            .transpose()?,
        host_id: HostId::from_uuid(uuid_from_blob(row.get(2)?)?),
        project_id: row
            .get::<_, Option<Vec<u8>>>(3)?
            .map(|value| uuid_from_blob(value).map(ProjectId::from_uuid))
            .transpose()?,
        action_name: row.get(4)?,
        command_snapshot: row.get(5)?,
        mode: serde_json::from_str(&row.get::<_, String>(6)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                6,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        cwd_snapshot: row.get(7)?,
        status: serde_json::from_str(&row.get::<_, String>(8)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                8,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        started_at_ms: optional_u64_column(row, 9)?,
        finished_at_ms: optional_u64_column(row, 10)?,
        exit_code: row.get(11)?,
        remote_session_ref: row.get(12)?,
        stdout_preview: row.get(13)?,
        stderr_preview: row.get(14)?,
        output_bytes: u64_column(row, 15)?,
        last_reconciled_at_ms: optional_u64_column(row, 16)?,
    })
}

fn uuid_from_blob(value: Vec<u8>) -> rusqlite::Result<Uuid> {
    Uuid::from_slice(&value).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Blob, Box::new(error))
    })
}
