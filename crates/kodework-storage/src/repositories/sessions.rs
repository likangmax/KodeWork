use super::json_from;
use crate::StorageError;
use kodework_domain::{HostId, ProjectId, Session, SessionId, SessionState};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

/// Sessions: tmux/Herdr attachment records.
pub struct SessionRepository<'a> {
    connection: &'a Connection,
}

impl<'a> SessionRepository<'a> {
    #[must_use]
    pub fn new(connection: &'a Connection) -> Self {
        Self { connection }
    }

    pub fn create(&self, session: &Session) -> Result<(), StorageError> {
        self.connection.execute(
            "INSERT INTO sessions (id, host_id, project_id, runtime, external_ref, state)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id_to_blob!(session.id),
                id_to_blob!(session.host_id),
                session.project_id.map(|id| id_to_blob!(id)),
                json_from(&session.runtime)?,
                session.external_ref,
                json_from(&session.state)?,
            ],
        )?;
        Ok(())
    }

    pub fn update_state(&self, id: SessionId, state: SessionState) -> Result<(), StorageError> {
        self.connection.execute(
            "UPDATE sessions SET state = ?1 WHERE id = ?2",
            params![json_from(&state)?, id_to_blob!(id)],
        )?;
        Ok(())
    }

    pub fn list_by_host(&self, host_id: HostId) -> Result<Vec<Session>, StorageError> {
        let mut statement = self.connection.prepare(
            "SELECT id, host_id, project_id, runtime, external_ref, state
             FROM sessions WHERE host_id = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map(params![id_to_blob!(host_id)], read_session)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn get(&self, id: SessionId) -> Result<Option<Session>, StorageError> {
        let session = self
            .connection
            .query_row(
                "SELECT id, host_id, project_id, runtime, external_ref, state FROM sessions WHERE id = ?1",
                params![id_to_blob!(id)],
                read_session,
            )
            .optional()?;
        Ok(session)
    }
}

fn read_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<Session> {
    let project_blob: Option<Vec<u8>> = row.get(2)?;
    let project_id = match project_blob {
        Some(bytes) => {
            let uuid = Uuid::from_slice(&bytes).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    2,
                    rusqlite::types::Type::Blob,
                    Box::new(error),
                )
            })?;
            Some(ProjectId::from_uuid(uuid))
        }
        None => None,
    };
    Ok(Session {
        id: blob_to_id!(row, 0, SessionId),
        host_id: blob_to_id!(row, 1, HostId),
        project_id,
        runtime: serde_json::from_str(&row.get::<_, String>(3)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                3,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        external_ref: row.get(4)?,
        state: serde_json::from_str(&row.get::<_, String>(5)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                5,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
    })
}
