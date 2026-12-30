//! The servers of a session, those saved in Settings with which session was lent them, and the key
//! store entries that could not be deleted.
//!
//! What is saved in Settings has tables of its own. This and every older version deletes the rows
//! and the entries of sessions that are gone: nothing of the book may look like one of those.

use super::{Result, Store};
use rusqlite::{params, Row};
use switchyard_proto::SAVED_OWNER;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredServer {
    pub session_id: String,
    pub id: String,
    pub position: i64,
    /// Core's own JSON: the `Server`, and the accepted and offered key in full.
    pub data: String,
}

/// A connection saved in Settings. It belongs to no session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedServer {
    pub id: String,
    pub position: i64,
    /// The same JSON as `StoredServer::data`.
    pub data: String,
}

fn saved_server(row: &Row) -> rusqlite::Result<SavedServer> {
    Ok(SavedServer {
        id: row.get(0)?,
        position: row.get(1)?,
        data: row.get(2)?,
    })
}

/// Where the note of a key store entry stands. Its name decides, so that no caller can put an
/// entry of the book where an older version deletes it.
fn leftovers_table(account: &str) -> &'static str {
    match account.split_once('.') {
        Some((SAVED_OWNER, _)) => "saved_secret_leftovers",
        _ => "server_secret_leftovers",
    }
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

    /// Every connection saved in Settings, in the order they were added.
    pub fn saved_servers(&self) -> Result<Vec<SavedServer>> {
        let conn = self.reading();
        let mut stmt =
            conn.prepare("SELECT id, position, data FROM saved_servers ORDER BY position, id")?;
        let rows = stmt.query_map([], saved_server)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Adds a saved connection, or replaces the data of one with the same id. A replaced one
    /// keeps the position it was added at.
    pub fn put_saved_server(&self, server: &SavedServer) -> Result<()> {
        self.conn().execute(
            "INSERT INTO saved_servers (id, position, data) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET data = excluded.data",
            params![server.id, server.position, server.data],
        )?;
        Ok(())
    }

    /// Deletes a saved connection and every grant of it. False when there was none.
    pub fn delete_saved_server(&self, id: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM session_grants WHERE saved_id = ?1", [id])?;
        let changed = tx.execute("DELETE FROM saved_servers WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(changed > 0)
    }

    /// The saved connections that a session was lent, as they are now.
    pub fn saved_servers_of(&self, session_id: &str) -> Result<Vec<SavedServer>> {
        let conn = self.reading();
        let mut stmt = conn.prepare(
            "SELECT id, position, data FROM saved_servers
             WHERE id IN (SELECT saved_id FROM session_grants WHERE session_id = ?1)
             ORDER BY position, id",
        )?;
        let rows = stmt.query_map([session_id], saved_server)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Lends a session exactly these saved connections: earlier grants of it go.
    pub fn set_grants(&self, session_id: &str, saved_ids: &[String]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM session_grants WHERE session_id = ?1",
            [session_id],
        )?;
        for saved_id in saved_ids {
            tx.execute(
                "INSERT OR IGNORE INTO session_grants (session_id, saved_id) VALUES (?1, ?2)",
                [session_id, saved_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Takes back what a session was lent; the connections stay. False when it was lent nothing.
    pub fn delete_grants_of(&self, session_id: &str) -> Result<bool> {
        let changed = self.conn().execute(
            "DELETE FROM session_grants WHERE session_id = ?1",
            [session_id],
        )?;
        Ok(changed > 0)
    }

    /// The sessions that were lent this saved connection.
    pub fn sessions_granted(&self, saved_id: &str) -> Result<Vec<String>> {
        let conn = self.reading();
        let mut stmt = conn.prepare(
            "SELECT session_id FROM session_grants WHERE saved_id = ?1 ORDER BY session_id",
        )?;
        let rows = stmt.query_map([saved_id], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn sessions_with_grants(&self) -> Result<Vec<String>> {
        let conn = self.reading();
        let mut stmt =
            conn.prepare("SELECT DISTINCT session_id FROM session_grants ORDER BY session_id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Writes down that a key store entry could not be deleted, so it is tried again later.
    pub fn note_secret_leftover(&self, account: &str) -> Result<()> {
        let table = leftovers_table(account);
        self.conn().execute(
            &format!("INSERT OR IGNORE INTO {table} (account) VALUES (?1)"),
            [account],
        )?;
        Ok(())
    }

    /// The noted entries of sessions.
    pub fn secret_leftovers(&self) -> Result<Vec<String>> {
        self.leftovers_in("server_secret_leftovers")
    }

    /// The noted entries of connections saved in Settings.
    pub fn saved_secret_leftovers(&self) -> Result<Vec<String>> {
        self.leftovers_in("saved_secret_leftovers")
    }

    /// `table` is one of the two above, never input.
    fn leftovers_in(&self, table: &str) -> Result<Vec<String>> {
        let conn = self.reading();
        let mut stmt = conn.prepare(&format!("SELECT account FROM {table} ORDER BY account"))?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn clear_secret_leftover(&self, account: &str) -> Result<()> {
        let table = leftovers_table(account);
        self.conn().execute(
            &format!("DELETE FROM {table} WHERE account = ?1"),
            [account],
        )?;
        Ok(())
    }
}
