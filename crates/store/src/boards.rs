//! Jira boards: the tickets sent from them, the repositories the owner chose for them, and the
//! Inbox items that only a board put there.

use super::*;
use std::collections::HashSet;

/// A ticket that was sent from a board, with what Core needs to go on with it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StoredSend {
    pub board_id: u64,
    /// As the apps are told.
    pub send: BoardSend,
    /// The repository that was settled, and the branch to start from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    /// The branch of the agent, chosen once, so that a retry does not take another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// From when on a session of the ticket can be the one this send made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starting_since: Option<DateTime<Utc>>,
}

impl Store {
    pub fn put_board_send(&self, stored: &StoredSend) -> Result<()> {
        let conn = self.conn();
        let key = &stored.send.key;
        let data = replacement(&conn, "board_sends", "key", key, stored)?;
        conn.execute(
            "INSERT INTO board_sends (key, board_id, data) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET board_id = excluded.board_id, data = excluded.data",
            params![key, stored.board_id as i64, data],
        )?;
        Ok(())
    }

    pub fn board_send(&self, key: &str) -> Result<Option<StoredSend>> {
        get_doc(&self.conn(), "board_sends", "key", key)
    }

    /// In the order they were first sent.
    pub fn board_sends(&self) -> Result<Vec<StoredSend>> {
        list_docs(&self.conn(), "board_sends", "key", "ORDER BY rowid", [])
    }

    pub fn delete_board_send(&self, key: &str) -> Result<()> {
        self.conn()
            .execute("DELETE FROM board_sends WHERE key = ?1", [key])?;
        Ok(())
    }

    /// Notes that the owner chose this repository for a ticket of the project. A project can have
    /// several.
    pub fn remember_board_repo(&self, site: &str, project: &str, path: &str) -> Result<()> {
        self.conn().execute(
            "INSERT OR IGNORE INTO board_repos (site, project, path) VALUES (?1, ?2, ?3)",
            params![site, project, path],
        )?;
        Ok(())
    }

    pub fn is_board_repo(&self, site: &str, project: &str, path: &str) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM board_repos
                   WHERE site = ?1 AND project = ?2 AND path = ?3)";
        let conn = self.conn();
        Ok(conn.query_row(sql, [site, project, path], |r| r.get(0))?)
    }

    /// Stores the item of a ticket that the Inbox does not have, and notes it so that the Inbox
    /// does not show it. One that is there stays as it is. Both at once, so that no stop and no
    /// poll in between leaves one without the other. True when it was stored.
    pub fn put_board_item(&self, item: &SourceItem) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let there: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM source_items
             WHERE id = ?1 OR (source = ?2 AND external_id = ?3))",
            params![item.id, enum_text(&item.source), item.external_id],
            |r| r.get(0),
        )?;
        if !there {
            write_source_item(&tx, item)?;
            tx.execute(
                "INSERT OR IGNORE INTO board_items (item_id) VALUES (?1)",
                [&item.id],
            )?;
        }
        tx.commit()?;
        Ok(!there)
    }

    pub fn board_items(&self) -> Result<HashSet<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT item_id FROM board_items")?;
        let ids = stmt.query_map([], |r| r.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// True when there was a note.
    pub fn delete_board_item(&self, item_id: &str) -> Result<bool> {
        let deleted = self
            .conn()
            .execute("DELETE FROM board_items WHERE item_id = ?1", [item_id])?;
        Ok(deleted > 0)
    }
}
