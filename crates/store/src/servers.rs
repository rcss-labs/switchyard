//! The servers of a session, and the key store entries that could not be deleted.

use super::{Result, Store};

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
    pub fn servers_of(&self, _session_id: &str) -> Result<Vec<StoredServer>> {
        Ok(Vec::new())
    }

    pub fn put_server(&self, _server: &StoredServer) -> Result<()> {
        Ok(())
    }

    /// False when there was none.
    pub fn delete_server(&self, _session_id: &str, _id: &str) -> Result<bool> {
        Ok(false)
    }

    /// The ids of what was deleted.
    pub fn delete_servers_of(&self, _session_id: &str) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    pub fn sessions_with_servers(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    pub fn note_secret_leftover(&self, _account: &str) -> Result<()> {
        Ok(())
    }

    pub fn secret_leftovers(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    pub fn clear_secret_leftover(&self, _account: &str) -> Result<()> {
        Ok(())
    }
}
