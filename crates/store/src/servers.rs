//! The servers of a session, and the key store entries that could not be deleted.

use super::{Result, Store};
use rusqlite::params;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredServer {
    pub session_id: String,
    pub id: String,
    pub position: i64,
    /// Core's own JSON: the `Server`, and the accepted and offered key in full.
    pub data: String,
}

impl Store {
    /// In the order they were added.
    pub fn servers_of(&self, session_id: &str) -> Result<Vec<StoredServer>> {
        let conn = self.reading();
        let mut stmt = conn.prepare(
            "SELECT session_id, id, position, data FROM session_servers
             WHERE session_id = ?1 ORDER BY position, id",
        )?;
        let rows = stmt.query_map([session_id], |r| {
            Ok(StoredServer {
                session_id: r.get(0)?,
                id: r.get(1)?,
                position: r.get(2)?,
                data: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Adds a server, or replaces the data of one with the same id. A replaced server keeps
    /// the position it was added at.
    pub fn put_server(&self, server: &StoredServer) -> Result<()> {
        self.conn().execute(
            "INSERT INTO session_servers (session_id, id, position, data) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(session_id, id) DO UPDATE SET data = excluded.data",
            params![server.session_id, server.id, server.position, server.data],
        )?;
        Ok(())
    }

    /// False when there was none.
    pub fn delete_server(&self, session_id: &str, id: &str) -> Result<bool> {
        let changed = self.conn().execute(
            "DELETE FROM session_servers WHERE session_id = ?1 AND id = ?2",
            params![session_id, id],
        )?;
        Ok(changed > 0)
    }

    /// The ids of what was deleted.
    pub fn delete_servers_of(&self, session_id: &str) -> Result<Vec<String>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let ids = {
            let mut stmt = tx.prepare(
                "SELECT id FROM session_servers WHERE session_id = ?1 ORDER BY position, id",
            )?;
            let rows = stmt.query_map([session_id], |r| r.get::<_, String>(0))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        tx.execute(
            "DELETE FROM session_servers WHERE session_id = ?1",
            [session_id],
        )?;
        tx.commit()?;
        Ok(ids)
    }

    pub fn sessions_with_servers(&self) -> Result<Vec<String>> {
        let conn = self.reading();
        let mut stmt =
            conn.prepare("SELECT DISTINCT session_id FROM session_servers ORDER BY session_id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Writes down that a key store entry could not be deleted, so it is tried again later.
    pub fn note_secret_leftover(&self, account: &str) -> Result<()> {
        self.conn().execute(
            "INSERT OR IGNORE INTO server_secret_leftovers (account) VALUES (?1)",
            [account],
        )?;
        Ok(())
    }

    pub fn secret_leftovers(&self) -> Result<Vec<String>> {
        let conn = self.reading();
        let mut stmt =
            conn.prepare("SELECT account FROM server_secret_leftovers ORDER BY account")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn clear_secret_leftover(&self, account: &str) -> Result<()> {
        self.conn().execute(
            "DELETE FROM server_secret_leftovers WHERE account = ?1",
            [account],
        )?;
        Ok(())
    }
}
