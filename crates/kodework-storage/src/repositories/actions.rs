use super::{SqlU64, json_from, optional_u64_column};
use crate::StorageError;
use kodework_domain::{Action, ActionId, ProjectId};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

/// Actions: commands attached to a project.
pub struct ActionRepository<'a> {
    connection: &'a Connection,
}

impl<'a> ActionRepository<'a> {
    #[must_use]
    pub fn new(connection: &'a Connection) -> Self {
        Self { connection }
    }

    pub fn list_by_project(&self, project_id: ProjectId) -> Result<Vec<Action>, StorageError> {
        let mut statement = self.connection.prepare(
            "SELECT id, project_id, name, command, mode, cwd, timeout_ms, danger_level, confirmation, env_json
             FROM actions WHERE project_id = ?1 ORDER BY name COLLATE NOCASE",
        )?;
        let rows = statement.query_map(params![id_to_blob!(project_id)], read_action)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn get(&self, id: ActionId) -> Result<Option<Action>, StorageError> {
        let action = self
            .connection
            .query_row(
                "SELECT id, project_id, name, command, mode, cwd, timeout_ms, danger_level, confirmation, env_json
                 FROM actions WHERE id = ?1",
                params![id_to_blob!(id)],
                read_action,
            )
            .optional()?;
        Ok(action)
    }

    pub fn upsert(&self, action: &Action) -> Result<(), StorageError> {
        self.connection.execute(
            "INSERT INTO actions (id, project_id, name, command, mode, cwd, timeout_ms, danger_level, confirmation, env_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                project_id = excluded.project_id,
                name = excluded.name,
                command = excluded.command,
                mode = excluded.mode,
                cwd = excluded.cwd,
                timeout_ms = excluded.timeout_ms,
                danger_level = excluded.danger_level,
                confirmation = excluded.confirmation,
                env_json = excluded.env_json",
            params![
                id_to_blob!(action.id),
                id_to_blob!(action.project_id),
                action.name,
                action.command,
                json_from(&action.mode)?,
                action.cwd,
                action.timeout_ms.map(SqlU64),
                json_from(&action.danger_level)?,
                json_from(&action.confirmation)?,
                json_from(&action.env)?,
            ],
        )?;
        Ok(())
    }

    pub fn delete(&self, id: ActionId) -> Result<bool, StorageError> {
        let changed = self.connection.execute(
            "DELETE FROM actions WHERE id = ?1",
            params![id_to_blob!(id)],
        )?;
        Ok(changed != 0)
    }
}

fn read_action(row: &rusqlite::Row<'_>) -> rusqlite::Result<Action> {
    Ok(Action {
        id: blob_to_id!(row, 0, ActionId),
        project_id: blob_to_id!(row, 1, ProjectId),

        name: row.get(2)?,
        command: row.get(3)?,
        mode: serde_json::from_str(&row.get::<_, String>(4)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        cwd: row.get(5)?,
        timeout_ms: optional_u64_column(row, 6)?,
        danger_level: serde_json::from_str(&row.get::<_, String>(7)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                7,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        confirmation: serde_json::from_str(&row.get::<_, String>(8)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                8,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        env: serde_json::from_str(&row.get::<_, String>(9)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                9,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
    })
}
