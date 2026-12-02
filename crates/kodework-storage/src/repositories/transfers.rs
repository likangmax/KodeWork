use super::{json_from, optional_u64_column, u64_column, SqlU64};
use crate::StorageError;
use kodework_domain::{HostId, Transfer, TransferId, TransferStatus};
use rusqlite::{params, Connection};
use uuid::Uuid;

/// Transfers: SFTP transfer records with resumable progress.
pub struct TransferRepository<'a> {
    connection: &'a Connection,
}

impl<'a> TransferRepository<'a> {
    #[must_use]
    pub fn new(connection: &'a Connection) -> Self {
        Self { connection }
    }

    pub fn create(&self, transfer: &Transfer) -> Result<(), StorageError> {
        self.connection.execute(
            "INSERT INTO transfers (id, host_id, local_path, remote_path, direction, total_bytes, transferred_bytes, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id_to_blob!(transfer.id),
                id_to_blob!(transfer.host_id),
                transfer.local_path,
                transfer.remote_path,
                json_from(&transfer.direction)?,
                transfer.total_bytes.map(SqlU64),
                SqlU64(transfer.transferred_bytes),
                json_from(&transfer.status)?,
            ],
        )?;
        Ok(())
    }

    pub fn update_progress(
        &self,
        id: TransferId,
        transferred_bytes: u64,
        status: TransferStatus,
    ) -> Result<(), StorageError> {
        self.connection.execute(
            "UPDATE transfers SET transferred_bytes = ?1, status = ?2 WHERE id = ?3",
            params![
                SqlU64(transferred_bytes),
                json_from(&status)?,
                id_to_blob!(id)
            ],
        )?;
        Ok(())
    }

    pub fn list_by_host(&self, host_id: HostId) -> Result<Vec<Transfer>, StorageError> {
        let mut statement = self.connection.prepare(
            "SELECT id, host_id, local_path, remote_path, direction, total_bytes, transferred_bytes, status
             FROM transfers WHERE host_id = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map(params![id_to_blob!(host_id)], read_transfer)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}

fn read_transfer(row: &rusqlite::Row<'_>) -> rusqlite::Result<Transfer> {
    Ok(Transfer {
        id: blob_to_id!(row, 0, TransferId),
        host_id: blob_to_id!(row, 1, HostId),
        local_path: row.get(2)?,
        remote_path: row.get(3)?,
        direction: serde_json::from_str(&row.get::<_, String>(4)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        total_bytes: optional_u64_column(row, 5)?,
        transferred_bytes: u64_column(row, 6)?,
        status: serde_json::from_str(&row.get::<_, String>(7)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                7,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
    })
}
