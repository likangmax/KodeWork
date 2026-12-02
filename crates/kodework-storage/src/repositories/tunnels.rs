use crate::StorageError;
use kodework_domain::{HostId, Tunnel, TunnelId};
use rusqlite::{params, Connection};
use uuid::Uuid;

/// Tunnels: SSH local port forwarding records.
pub struct TunnelRepository<'a> {
    connection: &'a Connection,
}

impl<'a> TunnelRepository<'a> {
    #[must_use]
    pub fn new(connection: &'a Connection) -> Self {
        Self { connection }
    }

    pub fn create(&self, tunnel: &Tunnel) -> Result<(), StorageError> {
        self.connection.execute(
            "INSERT INTO tunnels (id, host_id, remote_host, remote_port, local_port, status, session_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id_to_blob!(tunnel.id),
                id_to_blob!(tunnel.host_id),
                tunnel.remote_host,
                tunnel.remote_port,
                tunnel.local_port,
                "open",
                Option::<Vec<u8>>::None,
            ],
        )?;
        Ok(())
    }

    pub fn list_by_host(&self, host_id: HostId) -> Result<Vec<Tunnel>, StorageError> {
        let mut statement = self.connection.prepare(
            "SELECT id, host_id, remote_host, remote_port, local_port FROM tunnels WHERE host_id = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map(params![id_to_blob!(host_id)], read_tunnel)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn delete(&self, id: TunnelId) -> Result<bool, StorageError> {
        let changed = self.connection.execute(
            "DELETE FROM tunnels WHERE id = ?1",
            params![id_to_blob!(id)],
        )?;
        Ok(changed != 0)
    }
}

fn read_tunnel(row: &rusqlite::Row<'_>) -> rusqlite::Result<Tunnel> {
    Ok(Tunnel {
        id: blob_to_id!(row, 0, TunnelId),
        host_id: blob_to_id!(row, 1, HostId),
        remote_host: row.get(2)?,
        remote_port: row.get(3)?,
        local_port: row.get(4)?,
    })
}
