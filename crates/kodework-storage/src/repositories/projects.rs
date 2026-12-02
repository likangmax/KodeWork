use super::json_from;
use crate::StorageError;
use kodework_domain::{HostId, Project, ProjectId};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

/// Projects: one per host.
pub struct ProjectRepository<'a> {
    connection: &'a Connection,
}

impl<'a> ProjectRepository<'a> {
    #[must_use]
    pub fn new(connection: &'a Connection) -> Self {
        Self { connection }
    }

    pub fn list_by_host(&self, host_id: HostId) -> Result<Vec<Project>, StorageError> {
        let mut statement = self.connection.prepare(
            "SELECT id, host_id, name, remote_cwd, preferred_runtime FROM projects WHERE host_id = ?1 ORDER BY name COLLATE NOCASE",
        )?;
        let rows = statement.query_map(params![id_to_blob!(host_id)], read_project)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn get(&self, id: ProjectId) -> Result<Option<Project>, StorageError> {
        let project = self
            .connection
            .query_row(
                "SELECT id, host_id, name, remote_cwd, preferred_runtime FROM projects WHERE id = ?1",
                params![id_to_blob!(id)],
                read_project,
            )
            .optional()?;
        Ok(project)
    }

    pub fn upsert(&self, project: &Project) -> Result<(), StorageError> {
        self.connection.execute(
            "INSERT INTO projects (id, host_id, name, remote_cwd, preferred_runtime)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                host_id = excluded.host_id,
                name = excluded.name,
                remote_cwd = excluded.remote_cwd,
                preferred_runtime = excluded.preferred_runtime",
            params![
                id_to_blob!(project.id),
                id_to_blob!(project.host_id),
                project.name,
                project.remote_cwd,
                json_from(&project.preferred_runtime)?,
            ],
        )?;
        Ok(())
    }

    pub fn delete(&self, id: ProjectId) -> Result<bool, StorageError> {
        let changed = self.connection.execute(
            "DELETE FROM projects WHERE id = ?1",
            params![id_to_blob!(id)],
        )?;
        Ok(changed != 0)
    }
}

fn read_project(row: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: blob_to_id!(row, 0, ProjectId),
        host_id: blob_to_id!(row, 1, HostId),
        name: row.get(2)?,
        remote_cwd: row.get(3)?,
        preferred_runtime: serde_json::from_str(&row.get::<_, String>(4)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
    })
}
