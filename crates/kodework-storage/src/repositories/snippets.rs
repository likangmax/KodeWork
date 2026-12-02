use crate::StorageError;
use kodework_domain::{Snippet, SnippetId};
use rusqlite::{params, Connection};
use uuid::Uuid;

/// Snippets: global paste-able command fragments.
pub struct SnippetRepository<'a> {
    connection: &'a Connection,
}

impl<'a> SnippetRepository<'a> {
    #[must_use]
    pub fn new(connection: &'a Connection) -> Self {
        Self { connection }
    }

    pub fn list_all(&self) -> Result<Vec<Snippet>, StorageError> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, text, sort_order FROM snippets ORDER BY sort_order, name COLLATE NOCASE",
        )?;
        let rows = statement.query_map([], read_snippet)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn upsert(&self, snippet: &Snippet) -> Result<(), StorageError> {
        self.connection.execute(
            "INSERT INTO snippets (id, name, text, sort_order)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                text = excluded.text,
                sort_order = excluded.sort_order",
            params![
                id_to_blob!(snippet.id),
                snippet.name,
                snippet.text,
                snippet.sort_order,
            ],
        )?;
        Ok(())
    }

    pub fn delete(&self, id: SnippetId) -> Result<bool, StorageError> {
        let changed = self.connection.execute(
            "DELETE FROM snippets WHERE id = ?1",
            params![id_to_blob!(id)],
        )?;
        Ok(changed != 0)
    }
}

fn read_snippet(row: &rusqlite::Row<'_>) -> rusqlite::Result<Snippet> {
    Ok(Snippet {
        id: blob_to_id!(row, 0, SnippetId),
        name: row.get(1)?,
        text: row.get(2)?,
        sort_order: row.get(3)?,
    })
}
