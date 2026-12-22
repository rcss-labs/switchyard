//! What the usage history screen is built from: state changes with their time, what is kept of a
//! session that is gone, usage by model, and the periods Core was not running.

use super::*;
use std::collections::{BTreeMap, HashMap};

fn parse_time(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn parse_wire<T: DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(text.to_string())).ok()
}

fn is_open(state: SessionState) -> bool {
    !matches!(
        state,
        SessionState::Done | SessionState::Failed | SessionState::Review
    )
}

/// Notes a change of state. A session with nothing recorded yet gets its first record whatever
/// its state is.
pub(crate) fn record_state(
    tx: &Transaction<'_>,
    session: &Session,
    at: DateTime<Utc>,
) -> Result<()> {
    let before: Option<String> = tx
        .query_row(
            "SELECT state FROM sessions WHERE id = ?1",
            [&session.id],
            |r| r.get(0),
        )
        .optional()?;
    let recorded: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM session_states WHERE session_id = ?1)",
        [&session.id],
        |r| r.get(0),
    )?;
    let state = enum_text(&session.state);
    if before.as_deref() != Some(state.as_str()) || !recorded {
        tx.execute(
            "INSERT INTO session_states (session_id, at, state) VALUES (?1, ?2, ?3)",
            params![session.id, timestamp(at), state],
        )?;
    }
    Ok(())
}

/// The name of the repository: the last path component. Scratch folders have none.
fn repo_name(session: &Session) -> Option<String> {
    if session.workspace_kind == WorkspaceKind::Scratch {
        return None;
    }
    let path = Path::new(session.repo_path.as_deref()?);
    path.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// Keeps what the history shows of a session, so it survives the session. Nothing else of the
/// session is copied: no path, prompt or branch.
pub(crate) fn remember_session(tx: &Transaction<'_>, session: &Session) -> Result<()> {
    tx.execute(
        "INSERT INTO session_history (session_id, name, agent, repo, created_at, ended_at, pull_request)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(session_id) DO UPDATE SET name = excluded.name, agent = excluded.agent,
           repo = excluded.repo, created_at = excluded.created_at, ended_at = excluded.ended_at,
           pull_request = MAX(pull_request, excluded.pull_request)",
        params![
            session.id,
            session.name,
            enum_text(&session.agent),
            repo_name(session),
            timestamp(session.created_at),
            session.ended_at.map(timestamp),
            session.pr_url.is_some()
        ],
    )?;
    Ok(())
}

/// The tool a model belongs to, when its name says so.
fn agent_of_model(model: &str) -> Option<AgentKind> {
    let model = model.to_ascii_lowercase();
    if model.contains("claude") {
        Some(AgentKind::Claude)
    } else if model.contains("gpt") || model.contains("codex") {
        Some(AgentKind::Codex)
    } else {
        None
    }
}

/// Usage rows of sessions deleted before history was kept have no `session_history` row, so the
/// history would list usage for a session it does not know. They get a row that says only what is
/// known: the tool when the recorded models name one, and nothing else (null name and dates).
fn adopt_orphan_usage(tx: &Transaction<'_>) -> Result<()> {
    let orphans: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT session_id FROM usage
             WHERE session_id NOT IN (SELECT session_id FROM session_history)",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for id in orphans {
        let mut stmt =
            tx.prepare("SELECT DISTINCT model FROM usage_models WHERE session_id = ?1")?;
        let models = stmt.query_map([&id], |r| r.get::<_, String>(0))?;
        let mut agent = None;
        for model in models {
            agent = agent.or(agent_of_model(&model?));
        }
        tx.execute(
            "INSERT INTO session_history (session_id, name, agent, repo, created_at, ended_at, pull_request)
             VALUES (?1, NULL, ?2, NULL, NULL, NULL, 0)",
            params![id, agent.as_ref().map(enum_text)],
        )?;
    }
    Ok(())
}

/// Worked and waited milliseconds inside `[from, to]`, leaving out `gaps`.
/// `changes` are the session's state changes, oldest first; the last one lasts until `now`.
fn times_ms(
    changes: &[(DateTime<Utc>, SessionState)],
    gaps: &[(DateTime<Utc>, DateTime<Utc>)],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    now: DateTime<Utc>,
) -> (i64, i64) {
    let (mut worked, mut waited) = (0, 0);
    for (i, (start, state)) in changes.iter().enumerate() {
        let end = changes.get(i + 1).map_or(now, |next| next.0);
        let (start, end) = ((*start).max(from), end.min(to));
        if end <= start {
            continue;
        }
        let silent: i64 = gaps
            .iter()
            .map(|(g_start, g_end)| {
                let (a, b) = ((*g_start).max(start), (*g_end).min(end));
                (b - a).num_milliseconds().max(0)
            })
            .sum();
        let counted = (end - start).num_milliseconds() - silent;
        match state {
            SessionState::Preparing | SessionState::Planning | SessionState::Running => {
                worked += counted
            }
            SessionState::WaitingOnMe => waited += counted,
            _ => {}
        }
    }
    (worked, waited)
}

impl Store {
    /// Sessions that existed before state changes were recorded start their record now, if they
    /// are still open, and the history learns their name. Older finished sessions have no times.
    pub(crate) fn adopt_existing_sessions(&self, now: DateTime<Utc>) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sessions: Vec<Session> =
            list_docs(&tx, "SELECT data FROM sessions ORDER BY created_at, id", [])?;
        for session in sessions {
            let known: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM session_history WHERE session_id = ?1)",
                [&session.id],
                |r| r.get(0),
            )?;
            if !known {
                remember_session(&tx, &session)?;
            }
            let recorded: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM session_states WHERE session_id = ?1)",
                [&session.id],
                |r| r.get(0),
            )?;
            if !recorded && is_open(session.state) {
                tx.execute(
                    "INSERT INTO session_states (session_id, at, state) VALUES (?1, ?2, ?3)",
                    params![session.id, timestamp(now), enum_text(&session.state)],
                )?;
            }
        }
        adopt_orphan_usage(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Core calls this regularly while it runs. When it was silent for longer than
    /// `max_silence` the time in between is recorded as a gap: Core was stopped, so what the
    /// sessions did then is unknown and is not counted. The gap starts at the last call, so up to
    /// one interval of work before the stop is not counted either.
    pub fn note_core_alive(&self, now: DateTime<Utc>, max_silence: chrono::Duration) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let last: Option<String> = tx
            .query_row("SELECT at FROM core_heartbeat WHERE id = 1", [], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(last) = last.as_deref().and_then(parse_time) {
            if now - last > max_silence {
                tx.execute(
                    "INSERT INTO recording_gaps (start, end) VALUES (?1, ?2)",
                    params![timestamp(last), timestamp(now)],
                )?;
            }
        }
        tx.execute(
            "INSERT INTO core_heartbeat (id, at) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET at = excluded.at",
            [timestamp(now)],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// `usage.history` for the days `from..=to` (docs/api.md, "Usage history"). The caller says
    /// when the first day begins and when the last one ends, in its calendar; times are counted
    /// inside that period, up to `now` at most.
    pub fn usage_history(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        period: (DateTime<Utc>, DateTime<Utc>),
        now: DateTime<Utc>,
    ) -> Result<UsageHistory> {
        let conn = self.conn();
        let period_start = period.0;
        let period_end = now.min(period.1);
        let entries = read_entries(&conn, from, to)?;

        let ids_with_usage: std::collections::BTreeSet<&str> =
            entries.iter().map(|e| e.session_id.as_str()).collect();
        let live_state: HashMap<String, SessionState> = {
            let mut stmt = conn.prepare("SELECT id, state FROM sessions")?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut map = HashMap::new();
            for row in rows {
                let (id, state) = row?;
                if let Some(state) = parse_wire(&state) {
                    map.insert(id, state);
                }
            }
            map
        };
        let last_change: HashMap<String, DateTime<Utc>> = {
            let mut stmt =
                conn.prepare("SELECT session_id, MAX(at) FROM session_states GROUP BY session_id")?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut map = HashMap::new();
            for row in rows {
                let (id, at) = row?;
                if let Some(at) = parse_time(&at) {
                    map.insert(id, at);
                }
            }
            map
        };
        let gaps: Vec<(DateTime<Utc>, DateTime<Utc>)> = {
            let mut stmt = conn.prepare("SELECT start, end FROM recording_gaps")?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut list = Vec::new();
            for row in rows {
                let (a, b) = row?;
                if let (Some(a), Some(b)) = (parse_time(&a), parse_time(&b)) {
                    list.push((a, b));
                }
            }
            list
        };
        let mut allowed: HashMap<String, u32> = HashMap::new();
        let mut denied: HashMap<String, u32> = HashMap::new();
        // The database narrows it to decisions around the period (a second to spare either way);
        // the exact bounds are checked on the parsed times. Only three columns are read.
        let deny = enum_text(&ApprovalDecision::Deny);
        let (from_text, to_text) = (
            timestamp(period_start - chrono::Duration::seconds(1)),
            timestamp(period_end + chrono::Duration::seconds(1)),
        );
        {
            let mut stmt = conn.prepare(
                "SELECT session_id, decision,
                        COALESCE(json_extract(data, '$.decided_at'), requested_at)
                 FROM approvals
                 WHERE decision IS NOT NULL
                   AND julianday(COALESCE(json_extract(data, '$.decided_at'), requested_at))
                       BETWEEN julianday(?1) AND julianday(?2)",
            )?;
            let rows = stmt.query_map([&from_text, &to_text], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (session_id, decision, when) = row?;
                let Some(when) = parse_time(&when) else {
                    continue;
                };
                if when < period_start || when > period_end {
                    continue;
                }
                let counter = if decision == deny {
                    &mut denied
                } else {
                    &mut allowed
                };
                *counter.entry(session_id).or_default() += 1;
            }
        }

        let mut stmt = conn.prepare(
            "SELECT session_id, name, agent, repo, created_at, ended_at, pull_request
             FROM session_history ORDER BY created_at, session_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, bool>(6)?,
            ))
        })?;
        let mut sessions = Vec::new();
        for row in rows {
            let (id, name, agent, repo, created, ended, pull_request) = row?;
            // null is "not known"; a value that cannot be read is a damaged row and is left out
            let created_at = match created.as_deref().map(parse_time) {
                None => None,
                Some(Some(t)) => Some(t),
                Some(None) => continue,
            };
            let agent = match agent.as_deref().map(parse_wire::<AgentKind>) {
                None => None,
                Some(Some(a)) => Some(a),
                Some(None) => continue,
            };
            let ended_at = ended.as_deref().and_then(parse_time);
            let state = live_state.get(&id).copied();
            let ends = match state {
                Some(s) if is_open(s) => Some(now),
                _ => ended_at
                    .or_else(|| last_change.get(&id).copied())
                    .or(created_at),
            };
            // without a start it cannot be placed in the period: it is listed for its usage only
            let active = matches!((created_at, ends), (Some(start), Some(end))
                if start < period_end && end >= period_start);
            if !active && !ids_with_usage.contains(id.as_str()) {
                continue;
            }
            let mut changes_stmt = conn.prepare(
                "SELECT at, state FROM session_states WHERE session_id = ?1 ORDER BY at, rowid",
            )?;
            let changes: Vec<(DateTime<Utc>, SessionState)> = changes_stmt
                .query_map([&id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .filter_map(|row| row.ok())
                .filter_map(|(at, state)| Some((parse_time(&at)?, parse_wire(&state)?)))
                .collect();
            let (worked_seconds, waited_seconds) = if changes.is_empty() {
                (None, None)
            } else {
                let (worked, waited) = times_ms(&changes, &gaps, period_start, period_end, now);
                (Some((worked / 1000) as u64), Some((waited / 1000) as u64))
            };
            sessions.push(UsageSession {
                approvals_allowed: allowed.get(&id).copied().unwrap_or(0),
                approvals_denied: denied.get(&id).copied().unwrap_or(0),
                id,
                name,
                agent,
                repo,
                state,
                created_at,
                ended_at,
                worked_seconds,
                waited_seconds,
                pull_request,
            });
        }
        let times_since: Option<String> =
            conn.query_row("SELECT MIN(at) FROM session_states", [], |r| r.get(0))?;
        Ok(UsageHistory {
            from,
            to,
            times_since: times_since.as_deref().and_then(parse_time),
            entries,
            sessions,
        })
    }
}

/// Usage rows of the days, by model where models were recorded and with `model: None` for a
/// (session, day) that was recorded without. Rows with nothing in them are left out.
fn read_entries(conn: &Connection, from: NaiveDate, to: NaiveDate) -> Result<Vec<UsageEntry>> {
    fn usage_of(r: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<TokenUsage> {
        Ok(TokenUsage {
            input_tokens: r.get::<_, i64>(at)? as u64,
            output_tokens: r.get::<_, i64>(at + 1)? as u64,
            cache_read_tokens: r.get::<_, i64>(at + 2)? as u64,
            cache_write_tokens: r.get::<_, i64>(at + 3)? as u64,
            estimated_cost_usd: r.get(at + 4)?,
            unpriced_models: parse_models(&r.get::<_, String>(at + 5)?),
        })
    }
    let (from, to) = (from.to_string(), to.to_string());
    let mut by_model: BTreeMap<(String, String), BTreeMap<String, TokenUsage>> = BTreeMap::new();
    let mut stmt = conn.prepare(
        "SELECT day, session_id, model, input_tokens, output_tokens, cache_read_tokens,
                cache_write_tokens, estimated_cost_usd, unpriced_models
         FROM usage_models WHERE day >= ?1 AND day <= ?2",
    )?;
    let rows = stmt.query_map([&from, &to], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            usage_of(r, 3)?,
        ))
    })?;
    for row in rows {
        let (day, session, model, usage) = row?;
        by_model
            .entry((day, session))
            .or_default()
            .insert(model, usage);
    }
    let mut stmt = conn.prepare(
        "SELECT day, session_id, input_tokens, output_tokens, cache_read_tokens,
                cache_write_tokens, estimated_cost_usd, unpriced_models
         FROM usage WHERE day >= ?1 AND day <= ?2 ORDER BY day, session_id",
    )?;
    let rows = stmt.query_map([&from, &to], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            usage_of(r, 2)?,
        ))
    })?;
    let mut entries = Vec::new();
    for row in rows {
        let (day, session, total) = row?;
        let Ok(date) = NaiveDate::parse_from_str(&day, "%Y-%m-%d") else {
            continue;
        };
        let parts: Vec<(Option<String>, TokenUsage)> =
            match by_model.remove(&(day, session.clone())) {
                Some(models) => models.into_iter().map(|(m, u)| (Some(m), u)).collect(),
                None => vec![(None, total)],
            };
        for (model, usage) in parts {
            let empty = usage.input_tokens
                + usage.output_tokens
                + usage.cache_read_tokens
                + usage.cache_write_tokens
                == 0
                && usage.estimated_cost_usd == 0.0;
            if !empty {
                entries.push(UsageEntry {
                    day: date,
                    session_id: session.clone(),
                    model,
                    usage,
                });
            }
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, h, m, 0).unwrap()
    }

    #[test]
    fn time_in_a_gap_is_not_counted() {
        let changes = [(at(8, 0), SessionState::Running)];
        let gaps = [(at(9, 0), at(10, 0))];
        let (worked, waited) = times_ms(&changes, &gaps, at(0, 0), at(12, 0), at(12, 0));
        assert_eq!((worked, waited), (3 * 3600 * 1000, 0));
    }
}
