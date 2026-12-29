//! Versioned migrations. `PRAGMA user_version` holds the number of applied entries.
//! Append new entries; never edit an applied one.

use crate::{Result, StoreError};
use rusqlite::Connection;

const MIGRATIONS: &[&str] = &[
    // 1: initial schema. `data` holds the proto document; other columns are for lookup and ordering.
    "CREATE TABLE settings (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL);
     CREATE TABLE source_items (
        id TEXT PRIMARY KEY, source TEXT NOT NULL, external_id TEXT NOT NULL,
        updated_at TEXT NOT NULL, data TEXT NOT NULL, UNIQUE (source, external_id));
     CREATE TABLE sessions (
        id TEXT PRIMARY KEY, state TEXT NOT NULL, agent TEXT NOT NULL,
        source_item_id TEXT, created_at TEXT NOT NULL, data TEXT NOT NULL);
     CREATE INDEX sessions_state ON sessions (state);
     CREATE TABLE policy_profiles (name TEXT PRIMARY KEY, data TEXT NOT NULL);
     CREATE TABLE credentials (name TEXT PRIMARY KEY, data TEXT NOT NULL);
     CREATE TABLE hosts (name TEXT PRIMARY KEY, data TEXT NOT NULL);
     CREATE TABLE repos (path TEXT PRIMARY KEY, data TEXT NOT NULL);
     CREATE TABLE notes (
        id TEXT PRIMARY KEY, session_id TEXT NOT NULL, created_at TEXT NOT NULL, data TEXT NOT NULL);
     CREATE INDEX notes_session ON notes (session_id);
     CREATE TABLE approvals (
        id TEXT PRIMARY KEY, session_id TEXT NOT NULL, decision TEXT,
        requested_at TEXT NOT NULL, data TEXT NOT NULL);
     CREATE INDEX approvals_session ON approvals (session_id);
     CREATE TABLE usage (
        session_id TEXT NOT NULL, day TEXT NOT NULL,
        input_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL,
        cache_read_tokens INTEGER NOT NULL, cache_write_tokens INTEGER NOT NULL,
        estimated_cost_usd REAL NOT NULL,
        PRIMARY KEY (session_id, day));",
    // 2: models whose usage could not be priced, as a JSON array of strings.
    "ALTER TABLE usage ADD COLUMN unpriced_models TEXT NOT NULL DEFAULT '[]';",
    // 3: usage history. `usage_models` is the per-model split of a `usage` row; a (session, day)
    // has model rows or none (days recorded before models were kept). `session_states` records each
    // change of a session's state with its time; it keeps rows of discarded sessions.
    // `session_history` keeps only what the history screen shows of a session that is gone: its
    // name, agent, repository name, dates and whether it ended in a pull request. Name, agent and
    // dates are null for a session deleted before history was kept: they are not known.
    // `core_heartbeat` and `recording_gaps` tell when Core was not running, so that time is not
    // counted as work.
    "CREATE TABLE usage_models (
        session_id TEXT NOT NULL, day TEXT NOT NULL, model TEXT NOT NULL,
        input_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL,
        cache_read_tokens INTEGER NOT NULL, cache_write_tokens INTEGER NOT NULL,
        estimated_cost_usd REAL NOT NULL, unpriced_models TEXT NOT NULL DEFAULT '[]',
        PRIMARY KEY (session_id, day, model));
     CREATE INDEX usage_models_day ON usage_models (day);
     CREATE TABLE session_states (
        session_id TEXT NOT NULL, at TEXT NOT NULL, state TEXT NOT NULL);
     CREATE INDEX session_states_session ON session_states (session_id, at);
     CREATE TABLE session_history (
        session_id TEXT PRIMARY KEY, name TEXT, agent TEXT, repo TEXT,
        created_at TEXT, ended_at TEXT, pull_request INTEGER NOT NULL DEFAULT 0);
     CREATE TABLE core_heartbeat (id INTEGER PRIMARY KEY CHECK (id = 1), at TEXT NOT NULL);
     CREATE TABLE recording_gaps (start TEXT NOT NULL, end TEXT NOT NULL);",
    // 4: usage for each engine of an agent. Rows from before get the engine the agent has now: of
    // its session, which version 2 had without a history row, else of its history. '' is an agent
    // that is gone and of which the engine was never recorded.
    "CREATE TABLE usage_by_engine (
        session_id TEXT NOT NULL, day TEXT NOT NULL, agent TEXT NOT NULL,
        input_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL,
        cache_read_tokens INTEGER NOT NULL, cache_write_tokens INTEGER NOT NULL,
        estimated_cost_usd REAL NOT NULL, unpriced_models TEXT NOT NULL DEFAULT '[]',
        PRIMARY KEY (session_id, day, agent));
     INSERT INTO usage_by_engine
        SELECT session_id, day,
            COALESCE((SELECT agent FROM sessions WHERE id = u.session_id),
                     (SELECT h.agent FROM session_history AS h WHERE h.session_id = u.session_id), ''),
            input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
            estimated_cost_usd, unpriced_models
        FROM usage AS u;
     DROP TABLE usage;
     ALTER TABLE usage_by_engine RENAME TO usage;
     CREATE TABLE usage_models_by_engine (
        session_id TEXT NOT NULL, day TEXT NOT NULL, agent TEXT NOT NULL, model TEXT NOT NULL,
        input_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL,
        cache_read_tokens INTEGER NOT NULL, cache_write_tokens INTEGER NOT NULL,
        estimated_cost_usd REAL NOT NULL, unpriced_models TEXT NOT NULL DEFAULT '[]',
        PRIMARY KEY (session_id, day, agent, model));
     INSERT INTO usage_models_by_engine
        SELECT session_id, day,
            COALESCE((SELECT agent FROM sessions WHERE id = u.session_id),
                     (SELECT h.agent FROM session_history AS h WHERE h.session_id = u.session_id), ''),
            model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
            estimated_cost_usd, unpriced_models
        FROM usage_models AS u;
     DROP TABLE usage_models;
     ALTER TABLE usage_models_by_engine RENAME TO usage_models;
     CREATE INDEX usage_models_day ON usage_models (day);",
];

pub(crate) fn migrate(conn: &mut Connection) -> Result<()> {
    let supported = MIGRATIONS.len() as i64;
    let found: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if found > supported {
        return Err(StoreError::SchemaTooNew { found, supported });
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", index as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}
