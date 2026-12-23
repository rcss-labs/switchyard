//! SQLite persistence for Switchyard Core.
//!
//! One [`Store`] wraps a single connection behind a mutex, so it is `Send + Sync`
//! and can be shared as `Arc<Store>`. Calls are short blocking operations; async
//! callers should use `tokio::task::spawn_blocking` for anything on a hot path.
//!
//! Entities are stored as JSON documents (the `switchyard-proto` serde shape) with
//! a few indexed columns beside them. Enum columns hold the serde names
//! (`waiting_on_me`, `jira`, ...), never numeric codes. The store seeds nothing.

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use switchyard_proto::*;

mod history;
mod schema;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("stored document is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// The document was written by a later Switchyard, or is damaged. It is left as it is.
    #[error("{0} was saved by a later version of Switchyard; this version leaves it as it is")]
    NotUnderstood(String),
    /// The requested row does not exist.
    #[error("not found: {0}")]
    NotFound(String),
    /// The write lost a race or repeats a one-shot action (for example a second approval decision).
    #[error("conflict: {0}")]
    Conflict(String),
    /// The database was written by a newer Switchyard.
    #[error("database schema version {found} is newer than supported version {supported}")]
    SchemaTooNew { found: i64, supported: i64 },
}

pub type Result<T> = std::result::Result<T, StoreError>;

pub struct Store {
    conn: Mutex<Connection>,
}

/// Serde name of a unit-variant enum, for text columns.
fn enum_text<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => s,
        other => unreachable!("wire enums serialize to strings, got {other:?}"),
    }
}

fn to_json<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

/// Reads one document, and names it once in the log when this version cannot. Not the reason:
/// it can quote the document.
fn from_json<T: DeserializeOwned>(table: &str, key: &str, text: &str) -> Result<T> {
    static NAMED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    serde_json::from_str(text).map_err(|_| {
        let what = format!("{table} {key}");
        let mut named = NAMED.lock().unwrap_or_else(|e| e.into_inner());
        if named.insert(what.clone()) {
            tracing::warn!(
                "this version cannot read {what} in the database; it is kept as it is and left out"
            );
        }
        StoreError::NotUnderstood(what)
    })
}

/// The document to store for `value` in place of the one with this key. What a later version
/// added to the stored one is carried over; one that cannot be read is not replaced.
fn replacement<T: Serialize + DeserializeOwned>(
    conn: &Connection,
    table: &str,
    key_column: &str,
    key: &str,
    value: &T,
) -> Result<String> {
    let Some(text) = doc_text(conn, table, key_column, key)? else {
        return to_json(value);
    };
    let understood: T = from_json(table, key, &text)?;
    let mut new = serde_json::to_value(value)?;
    keep_unknown(
        &serde_json::from_str(&text)?,
        &serde_json::to_value(understood)?,
        &mut new,
    );
    to_json(&new)
}

/// Adds the fields of `stored` that this version does not know (they are missing in `understood`,
/// what it made of the same document) to `new`. Inside lists nothing is matched up.
fn keep_unknown(stored: &Value, understood: &Value, new: &mut Value) {
    let (Value::Object(stored), Value::Object(understood), Value::Object(new)) =
        (stored, understood, new)
    else {
        return;
    };
    for (name, value) in stored {
        match (understood.get(name), new.get_mut(name)) {
            (None, None) => {
                new.insert(name.clone(), value.clone());
            }
            (Some(known), Some(new)) => keep_unknown(value, known, new),
            _ => {}
        }
    }
}

fn doc_text(conn: &Connection, table: &str, key_column: &str, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            &format!("SELECT data FROM {table} WHERE {key_column} = ?1"),
            [key],
            |row| row.get(0),
        )
        .optional()?)
}

/// Reads one document by key. `table` and `key_column` are internal constants, never user input.
fn get_doc<T: DeserializeOwned>(
    conn: &Connection,
    table: &str,
    key_column: &str,
    key: &str,
) -> Result<Option<T>> {
    doc_text(conn, table, key_column, key)?
        .map(|t| from_json(table, key, &t))
        .transpose()
}

/// The documents this version can read, of `SELECT <key>, data FROM <table>` and what follows.
fn list_docs<T: DeserializeOwned>(
    conn: &Connection,
    table: &str,
    key_column: &str,
    rest: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<T>> {
    let mut stmt = conn.prepare(&format!("SELECT {key_column}, data FROM {table} {rest}"))?;
    let rows = stmt.query_map(args, |row| {
        Ok((row.get::<_, SqlValue>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (key, text) = row?;
        let key = match key {
            SqlValue::Text(key) => key,
            other => format!("{other:?}"),
        };
        out.extend(from_json(table, &key, &text).ok());
    }
    Ok(out)
}

fn delete_doc(conn: &Connection, table: &str, key_column: &str, key: &str) -> Result<()> {
    let n = conn.execute(
        &format!("DELETE FROM {table} WHERE {key_column} = ?1"),
        [key],
    )?;
    if n == 0 {
        return Err(StoreError::NotFound(format!("{table} {key}")));
    }
    Ok(())
}

impl Store {
    /// Opens (creating if needed) the database at `path`: parent directories are
    /// created, the file is private to the owner (0600, including WAL side files),
    /// WAL is enabled and pending migrations are applied.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        create_private_file(path)?;
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // SQLite creates -wal/-shm with the main file's mode; make sure they exist now and are private.
        conn.execute_batch("CREATE TABLE IF NOT EXISTS _touch (x); DROP TABLE _touch;")?;
        restrict_side_files(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        schema::migrate(&mut conn)?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.adopt_existing_sessions(Utc::now())?;
        Ok(store)
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves at worst a rolled-back transaction.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Current schema version (`PRAGMA user_version`).
    pub fn schema_version(&self) -> Result<i64> {
        Ok(self
            .conn()
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    /// Diagnostic helper: first column of the first row of `sql` as text. Not for application use.
    #[doc(hidden)]
    pub fn raw_text(&self, sql: &str) -> Result<String> {
        let value: rusqlite::types::Value = self.conn().query_row(sql, [], |r| r.get(0))?;
        Ok(match value {
            rusqlite::types::Value::Text(s) => s,
            other => format!("{other:?}"),
        })
    }

    // ---- Settings (single row) ----

    /// `None` until the first [`put_settings`](Self::put_settings); the caller decides on defaults.
    pub fn get_settings(&self) -> Result<Option<Settings>> {
        get_doc(&self.conn(), "settings", "id", "1")
    }

    pub fn put_settings(&self, settings: &Settings) -> Result<()> {
        let conn = self.conn();
        let data = replacement(&conn, "settings", "id", "1", settings)?;
        conn.execute(
            "INSERT INTO settings (id, data) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET data = excluded.data",
            [data],
        )?;
        Ok(())
    }

    // ---- Source items ----

    pub fn get_source_item(&self, id: &str) -> Result<Option<SourceItem>> {
        get_doc(&self.conn(), "source_items", "id", id)
    }

    /// Newest first.
    pub fn list_source_items(&self) -> Result<Vec<SourceItem>> {
        list_docs(
            &self.conn(),
            "source_items",
            "id",
            "ORDER BY updated_at DESC, id",
            [],
        )
    }

    pub fn delete_source_item(&self, id: &str) -> Result<()> {
        delete_doc(&self.conn(), "source_items", "id", id)
    }

    /// Inserts or refreshes an item identified by `(source, external_id)` and returns
    /// what is stored.
    ///
    /// For an existing item the stored `id`, `seen`, `dismissed` and `session_id`
    /// win over the incoming values (a poll knows nothing about them), except that
    /// an incoming `Some(session_id)` is kept. When `title`, `status` or `body`
    /// differ, a description of each difference is appended to `changes` and `seen`
    /// is cleared; `dismissed` is left alone. Marking the item seen clears `changes`.
    /// A Slack item's `status` is the type it was fetched as (mention, saved, reacted), and each
    /// type words the message its own way: when it changes, nothing is recorded as a difference.
    pub fn upsert_source_item(&self, incoming: &SourceItem) -> Result<SourceItem> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<(String, String)> = tx
            .query_row(
                "SELECT id, data FROM source_items WHERE source = ?1 AND external_id = ?2",
                params![enum_text(&incoming.source), incoming.external_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let stored = match existing {
            None => incoming.clone(),
            Some((id, text)) => {
                let old: SourceItem = from_json("source_items", &id, &text)?;
                let mut merged = incoming.clone();
                merged.id = old.id.clone();
                merged.seen = old.seen;
                merged.dismissed = old.dismissed;
                merged.changes = old.changes.clone();
                if merged.session_id.is_none() {
                    merged.session_id = old.session_id.clone();
                }
                let mut diffs = Vec::new();
                let other_type =
                    incoming.source == SourceKind::Slack && old.status != incoming.status;
                if old.title != incoming.title {
                    diffs.push(format!("title changed from {:?}", old.title));
                }
                if old.status != incoming.status {
                    diffs.push(format!(
                        "status changed from {:?} to {:?}",
                        old.status, incoming.status
                    ));
                }
                if old.body != incoming.body {
                    diffs.push("body changed".to_string());
                }
                if !diffs.is_empty() && !other_type {
                    merged.changes.extend(diffs);
                    merged.seen = false;
                }
                merged
            }
        };
        write_source_item(&tx, &stored)?;
        tx.commit()?;
        Ok(stored)
    }

    /// Sets `seen` and/or `dismissed` (`None` leaves a flag as is) and returns the item.
    /// Setting `seen` to true clears `changes`.
    pub fn set_source_item_flags(
        &self,
        id: &str,
        seen: Option<bool>,
        dismissed: Option<bool>,
    ) -> Result<SourceItem> {
        self.update_source_item(id, |item| {
            if let Some(seen) = seen {
                item.seen = seen;
                if seen {
                    item.changes.clear();
                }
            }
            if let Some(dismissed) = dismissed {
                item.dismissed = dismissed;
            }
        })
    }

    /// Dismisses the named items in one transaction and returns how many were not dismissed
    /// before. Unknown ids are skipped.
    pub fn dismiss_source_items(&self, ids: &[String]) -> Result<usize> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut dismissed = 0;
        for id in ids {
            let Some(mut item) = get_doc::<SourceItem>(&tx, "source_items", "id", id)? else {
                continue;
            };
            if !item.dismissed {
                item.dismissed = true;
                write_source_item(&tx, &item)?;
                dismissed += 1;
            }
        }
        tx.commit()?;
        Ok(dismissed)
    }

    /// Links (or with `None` unlinks) the session working on this item.
    pub fn set_source_item_session(
        &self,
        id: &str,
        session_id: Option<&str>,
    ) -> Result<SourceItem> {
        self.update_source_item(id, |item| item.session_id = session_id.map(str::to_owned))
    }

    fn update_source_item(
        &self,
        id: &str,
        change: impl FnOnce(&mut SourceItem),
    ) -> Result<SourceItem> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut item: SourceItem = get_doc(&tx, "source_items", "id", id)?
            .ok_or_else(|| StoreError::NotFound(format!("source_items {id}")))?;
        change(&mut item);
        write_source_item(&tx, &item)?;
        tx.commit()?;
        Ok(item)
    }

    // ---- Sessions ----

    pub fn get_session(&self, id: &str) -> Result<Option<Session>> {
        get_doc(&self.conn(), "sessions", "id", id)
    }

    /// Oldest first.
    pub fn list_sessions(&self) -> Result<Vec<Session>> {
        list_docs(
            &self.conn(),
            "sessions",
            "id",
            "ORDER BY created_at, id",
            [],
        )
    }

    pub fn upsert_session(&self, session: &Session) -> Result<()> {
        self.upsert_session_at(session, Utc::now())
    }

    /// Like [`upsert_session`](Self::upsert_session), with the time a change of state is
    /// recorded at. Every write of a session goes through here, so every state change is seen.
    pub fn upsert_session_at(&self, session: &Session, at: DateTime<Utc>) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let data = replacement(&tx, "sessions", "id", &session.id, session)?;
        history::record_state(&tx, session, at)?;
        history::remember_session(&tx, session)?;
        tx.execute(
            "INSERT INTO sessions (id, state, agent, source_item_id, created_at, data)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET state = excluded.state, agent = excluded.agent,
               source_item_id = excluded.source_item_id, created_at = excluded.created_at,
               data = excluded.data",
            params![
                session.id,
                enum_text(&session.state),
                enum_text(&session.agent),
                session.source_item_id,
                timestamp(session.created_at),
                data
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Deletes the session. Its usage, its state changes and the little the history keeps of it
    /// (name, agent, repository name, dates) stay.
    pub fn delete_session(&self, id: &str) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(session) = get_doc::<Session>(&tx, "sessions", "id", id)? {
            history::remember_session(&tx, &session)?;
        }
        delete_doc(&tx, "sessions", "id", id)?;
        tx.commit()?;
        Ok(())
    }

    // ---- Policy profiles (keyed by name) ----

    pub fn get_policy_profile(&self, name: &str) -> Result<Option<PolicyProfile>> {
        get_doc(&self.conn(), "policy_profiles", "name", name)
    }

    pub fn list_policy_profiles(&self) -> Result<Vec<PolicyProfile>> {
        list_docs(&self.conn(), "policy_profiles", "name", "ORDER BY name", [])
    }

    pub fn upsert_policy_profile(&self, profile: &PolicyProfile) -> Result<()> {
        self.upsert_named("policy_profiles", "name", &profile.name, profile)
    }

    pub fn delete_policy_profile(&self, name: &str) -> Result<()> {
        delete_doc(&self.conn(), "policy_profiles", "name", name)
    }

    // ---- Credential bindings (keyed by name) ----

    pub fn get_credential(&self, name: &str) -> Result<Option<CredentialBinding>> {
        get_doc(&self.conn(), "credentials", "name", name)
    }

    pub fn list_credentials(&self) -> Result<Vec<CredentialBinding>> {
        list_docs(&self.conn(), "credentials", "name", "ORDER BY name", [])
    }

    pub fn upsert_credential(&self, binding: &CredentialBinding) -> Result<()> {
        self.upsert_named("credentials", "name", &binding.name, binding)
    }

    pub fn delete_credential(&self, name: &str) -> Result<()> {
        delete_doc(&self.conn(), "credentials", "name", name)
    }

    // ---- Hosts (keyed by name) ----

    pub fn get_host(&self, name: &str) -> Result<Option<Host>> {
        get_doc(&self.conn(), "hosts", "name", name)
    }

    pub fn list_hosts(&self) -> Result<Vec<Host>> {
        list_docs(&self.conn(), "hosts", "name", "ORDER BY name", [])
    }

    pub fn upsert_host(&self, host: &Host) -> Result<()> {
        self.upsert_named("hosts", "name", &host.name, host)
    }

    pub fn delete_host(&self, name: &str) -> Result<()> {
        delete_doc(&self.conn(), "hosts", "name", name)
    }

    // ---- Repos (keyed by path) ----

    pub fn get_repo(&self, path: &str) -> Result<Option<RepoConfig>> {
        get_doc(&self.conn(), "repos", "path", path)
    }

    pub fn list_repos(&self) -> Result<Vec<RepoConfig>> {
        list_docs(&self.conn(), "repos", "path", "ORDER BY path", [])
    }

    pub fn upsert_repo(&self, repo: &RepoConfig) -> Result<()> {
        self.upsert_named("repos", "path", &repo.path, repo)
    }

    pub fn delete_repo(&self, path: &str) -> Result<()> {
        delete_doc(&self.conn(), "repos", "path", path)
    }

    fn upsert_named<T: Serialize + DeserializeOwned>(
        &self,
        table: &str,
        key_column: &str,
        key: &str,
        value: &T,
    ) -> Result<()> {
        let conn = self.conn();
        let data = replacement(&conn, table, key_column, key, value)?;
        conn.execute(
            &format!(
                "INSERT INTO {table} ({key_column}, data) VALUES (?1, ?2)
                 ON CONFLICT({key_column}) DO UPDATE SET data = excluded.data"
            ),
            params![key, data],
        )?;
        Ok(())
    }

    // ---- Notes ----

    pub fn get_note(&self, id: &str) -> Result<Option<Note>> {
        get_doc(&self.conn(), "notes", "id", id)
    }

    /// Notes of one session, oldest first.
    pub fn list_notes(&self, session_id: &str) -> Result<Vec<Note>> {
        list_docs(
            &self.conn(),
            "notes",
            "id",
            "WHERE session_id = ?1 ORDER BY created_at, id",
            [session_id],
        )
    }

    pub fn upsert_note(&self, note: &Note) -> Result<()> {
        let conn = self.conn();
        let data = replacement(&conn, "notes", "id", &note.id, note)?;
        conn.execute(
            "INSERT INTO notes (id, session_id, created_at, data) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET session_id = excluded.session_id,
               created_at = excluded.created_at, data = excluded.data",
            params![note.id, note.session_id, timestamp(note.created_at), data],
        )?;
        Ok(())
    }

    pub fn delete_note(&self, id: &str) -> Result<()> {
        delete_doc(&self.conn(), "notes", "id", id)
    }

    // ---- Approvals ----

    pub fn get_approval(&self, id: &str) -> Result<Option<Approval>> {
        get_doc(&self.conn(), "approvals", "id", id)
    }

    /// All approvals, oldest request first.
    pub fn list_approvals(&self) -> Result<Vec<Approval>> {
        list_docs(
            &self.conn(),
            "approvals",
            "id",
            "ORDER BY requested_at, id",
            [],
        )
    }

    /// Approvals still waiting for a decision, oldest request first.
    pub fn list_pending_approvals(&self) -> Result<Vec<Approval>> {
        list_docs(
            &self.conn(),
            "approvals",
            "id",
            "WHERE decision IS NULL ORDER BY requested_at, id",
            [],
        )
    }

    /// Stores a request. A decision already recorded in the database is never
    /// overwritten by this call; use [`decide_approval`](Self::decide_approval).
    pub fn upsert_approval(&self, approval: &Approval) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let decided: Option<Option<String>> = tx
            .query_row(
                "SELECT decision FROM approvals WHERE id = ?1",
                [&approval.id],
                |r| r.get(0),
            )
            .optional()?;
        if matches!(decided, Some(Some(_))) {
            return Err(StoreError::Conflict(format!(
                "approval {} is already decided",
                approval.id
            )));
        }
        let data = replacement(&tx, "approvals", "id", &approval.id, approval)?;
        tx.execute(
            "INSERT INTO approvals (id, session_id, decision, requested_at, data)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET session_id = excluded.session_id,
               decision = excluded.decision, requested_at = excluded.requested_at,
               data = excluded.data",
            params![
                approval.id,
                approval.session_id,
                approval.decision.as_ref().map(enum_text),
                timestamp(approval.requested_at),
                data
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_approval(&self, id: &str) -> Result<()> {
        delete_doc(&self.conn(), "approvals", "id", id)
    }

    /// Records the single decision for a pending approval and returns it.
    /// Atomic: of several concurrent callers exactly one succeeds; the others get
    /// `StoreError::Conflict`. An unknown id is `NotFound`.
    pub fn decide_approval(
        &self,
        id: &str,
        decision: ApprovalDecision,
        answered_from: AnsweredFrom,
        note: Option<&str>,
        decided_at: DateTime<Utc>,
    ) -> Result<Approval> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut approval: Approval = get_doc(&tx, "approvals", "id", id)?
            .ok_or_else(|| StoreError::NotFound(format!("approvals {id}")))?;
        if approval.decision.is_some() {
            return Err(StoreError::Conflict(format!(
                "approval {id} is already decided"
            )));
        }
        approval.decision = Some(decision);
        approval.answered_from = Some(answered_from);
        approval.note = note.map(str::to_owned);
        approval.decided_at = Some(decided_at);
        let data = replacement(&tx, "approvals", "id", id, &approval)?;
        tx.execute(
            "UPDATE approvals SET decision = ?2, data = ?3 WHERE id = ?1 AND decision IS NULL",
            params![id, enum_text(&decision), data],
        )?;
        tx.commit()?;
        Ok(approval)
    }

    // ---- Usage ----

    /// Records the latest cumulative usage of `session_id` for `day`, REPLACING any
    /// earlier figure for that pair. This is deliberately not additive: intake
    /// re-parses transcripts and reports running totals, so ingesting the same
    /// transcript twice leaves the numbers unchanged. Pass totals, never deltas.
    pub fn set_usage_total(
        &self,
        session_id: &str,
        day: NaiveDate,
        usage: &TokenUsage,
    ) -> Result<()> {
        self.conn().execute(
            "INSERT INTO usage (session_id, day, input_tokens, output_tokens,
                                cache_read_tokens, cache_write_tokens, estimated_cost_usd,
                                unpriced_models)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(session_id, day) DO UPDATE SET
               input_tokens = excluded.input_tokens, output_tokens = excluded.output_tokens,
               cache_read_tokens = excluded.cache_read_tokens,
               cache_write_tokens = excluded.cache_write_tokens,
               estimated_cost_usd = excluded.estimated_cost_usd,
               unpriced_models = excluded.unpriced_models",
            params![
                session_id,
                day.to_string(),
                to_i64(usage.input_tokens),
                to_i64(usage.output_tokens),
                to_i64(usage.cache_read_tokens),
                to_i64(usage.cache_write_tokens),
                usage.estimated_cost_usd,
                serde_json::to_string(&usage.unpriced_models)?
            ],
        )?;
        Ok(())
    }

    /// Replaces ALL usage rows of a session (totals and models, every day) in one transaction.
    /// A day that is not in `days` is removed, so a session never has days cut in two ways.
    pub fn replace_session_usage(&self, session_id: &str, days: &UsageDays) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM usage WHERE session_id = ?1", [session_id])?;
        tx.execute(
            "DELETE FROM usage_models WHERE session_id = ?1",
            [session_id],
        )?;
        for (day, (total, models)) in days {
            write_usage_day(&tx, session_id, *day, total, models)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Records the latest cumulative usage of a session for a day, in total and by model, in one
    /// step. The model rows of that (session, day) are replaced: a model that is no longer in
    /// `models` disappears, and a day recorded without models now has only model rows.
    pub fn set_usage_day(
        &self,
        session_id: &str,
        day: NaiveDate,
        total: &TokenUsage,
        models: &std::collections::BTreeMap<String, TokenUsage>,
    ) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM usage_models WHERE session_id = ?1 AND day = ?2",
            params![session_id, day.to_string()],
        )?;
        write_usage_day(&tx, session_id, day, total, models)?;
        tx.commit()?;
        Ok(())
    }

    /// What is recorded for one session and day, or None.
    pub fn usage_for_session_day(
        &self,
        session_id: &str,
        day: NaiveDate,
    ) -> Result<Option<TokenUsage>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                        estimated_cost_usd, unpriced_models
                 FROM usage WHERE session_id = ?1 AND day = ?2",
                params![session_id, day.to_string()],
                |r| {
                    Ok(TokenUsage {
                        input_tokens: r.get::<_, i64>(0)? as u64,
                        output_tokens: r.get::<_, i64>(1)? as u64,
                        cache_read_tokens: r.get::<_, i64>(2)? as u64,
                        cache_write_tokens: r.get::<_, i64>(3)? as u64,
                        estimated_cost_usd: r.get(4)?,
                        unpriced_models: parse_models(&r.get::<_, String>(5)?),
                    })
                },
            )
            .optional()?)
    }

    /// Sum over all sessions for one day (zeros when there is none).
    pub fn usage_for_day(&self, day: NaiveDate) -> Result<TokenUsage> {
        self.sum_usage("WHERE day = ?1", &day.to_string())
    }

    /// Sum over all days for one session (zeros when there is none).
    pub fn usage_for_session(&self, session_id: &str) -> Result<TokenUsage> {
        self.sum_usage("WHERE session_id = ?1", session_id)
    }

    /// Per-session totals for one day. Sessions without usage that day are absent.
    pub fn usage_by_session_for_day(
        &self,
        day: NaiveDate,
    ) -> Result<std::collections::BTreeMap<String, TokenUsage>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT session_id, input_tokens, output_tokens, cache_read_tokens,
                    cache_write_tokens, estimated_cost_usd, unpriced_models
             FROM usage WHERE day = ?1",
        )?;
        let rows = stmt.query_map([day.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                TokenUsage {
                    input_tokens: r.get::<_, i64>(1)? as u64,
                    output_tokens: r.get::<_, i64>(2)? as u64,
                    cache_read_tokens: r.get::<_, i64>(3)? as u64,
                    cache_write_tokens: r.get::<_, i64>(4)? as u64,
                    estimated_cost_usd: r.get(5)?,
                    unpriced_models: parse_models(&r.get::<_, String>(6)?),
                },
            ))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    fn sum_usage(&self, filter: &str, arg: &str) -> Result<TokenUsage> {
        let conn = self.conn();
        let mut total = conn.query_row(
            &format!(
                "SELECT COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0),
                        COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(cache_write_tokens),0),
                        COALESCE(SUM(estimated_cost_usd),0.0) FROM usage {filter}"
            ),
            [arg],
            |r| {
                Ok(TokenUsage {
                    input_tokens: r.get::<_, i64>(0)? as u64,
                    output_tokens: r.get::<_, i64>(1)? as u64,
                    cache_read_tokens: r.get::<_, i64>(2)? as u64,
                    cache_write_tokens: r.get::<_, i64>(3)? as u64,
                    estimated_cost_usd: r.get(4)?,
                    unpriced_models: Vec::new(),
                })
            },
        )?;
        let mut stmt = conn.prepare(&format!("SELECT unpriced_models FROM usage {filter}"))?;
        let lists = stmt.query_map([arg], |r| r.get::<_, String>(0))?;
        let mut models = std::collections::BTreeSet::new();
        for list in lists {
            models.extend(parse_models(&list?));
        }
        total.unpriced_models = models.into_iter().collect();
        Ok(total)
    }
}

/// Per day: the total and the figures by model.
pub type UsageDays = std::collections::BTreeMap<
    NaiveDate,
    (TokenUsage, std::collections::BTreeMap<String, TokenUsage>),
>;

fn write_usage_day(
    tx: &Transaction<'_>,
    session_id: &str,
    day: NaiveDate,
    total: &TokenUsage,
    models: &std::collections::BTreeMap<String, TokenUsage>,
) -> Result<()> {
    for (model, usage) in models {
        tx.execute(
            "INSERT INTO usage_models (session_id, day, model, input_tokens, output_tokens,
                cache_read_tokens, cache_write_tokens, estimated_cost_usd, unpriced_models)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                session_id,
                day.to_string(),
                model,
                to_i64(usage.input_tokens),
                to_i64(usage.output_tokens),
                to_i64(usage.cache_read_tokens),
                to_i64(usage.cache_write_tokens),
                usage.estimated_cost_usd,
                serde_json::to_string(&usage.unpriced_models)?
            ],
        )?;
    }
    tx.execute(
        "INSERT INTO usage (session_id, day, input_tokens, output_tokens,
                            cache_read_tokens, cache_write_tokens, estimated_cost_usd,
                            unpriced_models)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(session_id, day) DO UPDATE SET
           input_tokens = excluded.input_tokens, output_tokens = excluded.output_tokens,
           cache_read_tokens = excluded.cache_read_tokens,
           cache_write_tokens = excluded.cache_write_tokens,
           estimated_cost_usd = excluded.estimated_cost_usd,
           unpriced_models = excluded.unpriced_models",
        params![
            session_id,
            day.to_string(),
            to_i64(total.input_tokens),
            to_i64(total.output_tokens),
            to_i64(total.cache_read_tokens),
            to_i64(total.cache_write_tokens),
            total.estimated_cost_usd,
            serde_json::to_string(&total.unpriced_models)?
        ],
    )?;
    Ok(())
}

fn parse_models(json: &str) -> Vec<String> {
    serde_json::from_str(json).unwrap_or_default()
}

fn write_source_item(tx: &Transaction<'_>, item: &SourceItem) -> Result<()> {
    let data = replacement(tx, "source_items", "id", &item.id, item)?;
    tx.execute(
        "INSERT INTO source_items (id, source, external_id, updated_at, data)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET source = excluded.source,
           external_id = excluded.external_id, updated_at = excluded.updated_at,
           data = excluded.data",
        params![
            item.id,
            enum_text(&item.source),
            item.external_id,
            timestamp(item.updated_at),
            data
        ],
    )?;
    Ok(())
}

/// Fixed-width RFC 3339 so text ordering is chronological.
fn timestamp(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
}

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

#[cfg(unix)]
fn create_private_file(path: &Path) -> Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn create_private_file(path: &Path) -> Result<()> {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    Ok(())
}

#[cfg(unix)]
fn restrict_side_files(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for suffix in ["-wal", "-shm"] {
        let mut side = path.as_os_str().to_owned();
        side.push(suffix);
        if Path::new(&side).exists() {
            std::fs::set_permissions(&side, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn restrict_side_files(_path: &Path) -> Result<()> {
    Ok(())
}
