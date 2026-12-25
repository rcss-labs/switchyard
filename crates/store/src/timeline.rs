//! The timeline of all agents: pieces and sums from the recorded states. The sums are those of
//! `usage.history`, from the same code.

use super::history::{parse_time, parse_wire, read_gaps, Spans};
use super::*;
use std::collections::HashMap;

/// A time in one state, inside what was asked for, with Core running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateSpan {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub state: SessionState,
}

/// What was recorded of one agent in the span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedLane {
    pub id: String,
    pub name: Option<String>,
    pub agent: Option<AgentKind>,
    /// The name of its repository.
    pub repo: Option<String>,
    /// Still in the list.
    pub live: bool,
    /// Oldest first; none overlaps another.
    pub spans: Vec<StateSpan>,
    /// Its state changed inside the span.
    pub changed: bool,
    pub worked_seconds: u64,
    pub waited_seconds: u64,
    /// Pieces that would end before they begin: the clock was set back.
    pub left_out: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    /// In no particular order; also those with no span.
    pub lanes: Vec<RecordedLane>,
    pub gaps: Vec<(DateTime<Utc>, DateTime<Utc>)>,
    pub states_since: Option<DateTime<Utc>>,
}

struct Known {
    name: Option<String>,
    agent: Option<AgentKind>,
    repo: Option<String>,
    ended_at: Option<DateTime<Utc>>,
    live: bool,
}

type Row = (String, String, String);

impl Store {
    /// The recorded states from `from` to `to`, and nothing after `now`.
    pub fn timeline(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<Recorded> {
        // One snapshot, on the reader: nothing that records waits for this.
        let (rows, last, known, gaps, since) = {
            let mut conn = self.reading();
            let tx = conn.transaction()?;
            let read = |sql: &str, at: &str| -> Result<Vec<Row>> {
                let mut stmt = tx.prepare(sql)?;
                let rows = stmt.query_map([at], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            };
            let start = timestamp(from);
            // The state each agent had when the span began, then every change since.
            let mut rows = read(
                "SELECT session_id, at, state FROM session_states WHERE rowid IN
                   (SELECT MAX(rowid) FROM session_states WHERE at < ?1 GROUP BY session_id)",
                &start,
            )?;
            rows.extend(read(
                "SELECT session_id, at, state FROM session_states WHERE at >= ?1 ORDER BY rowid",
                &start,
            )?);
            let last: HashMap<String, String> = {
                let mut stmt = tx.prepare(
                    "SELECT session_id, MAX(at) FROM session_states GROUP BY session_id",
                )?;
                let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let known: HashMap<String, Known> = {
                let mut stmt = tx.prepare(
                    "SELECT h.session_id, h.name, h.agent, h.repo, h.ended_at, s.id IS NOT NULL
                     FROM session_history h LEFT JOIN sessions s ON s.id = h.session_id",
                )?;
                let rows = stmt.query_map([], |r| {
                    let agent: Option<String> = r.get(2)?;
                    let ended: Option<String> = r.get(4)?;
                    Ok((
                        r.get::<_, String>(0)?,
                        Known {
                            name: r.get(1)?,
                            agent: agent.as_deref().and_then(parse_wire),
                            repo: r.get(3)?,
                            ended_at: ended.as_deref().and_then(parse_time),
                            live: r.get(5)?,
                        },
                    ))
                })?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let gaps = read_gaps(&tx)?;
            let since: Option<String> =
                tx.query_row("SELECT MIN(at) FROM session_states", [], |r| r.get(0))?;
            (rows, last, known, gaps, since)
        };

        let mut changes: HashMap<String, Vec<(DateTime<Utc>, SessionState)>> = HashMap::new();
        for (id, at, state) in rows {
            if let (Some(at), Some(state)) = (parse_time(&at), parse_wire(&state)) {
                changes.entry(id).or_default().push((at, state));
            }
        }
        let until = to.min(now);
        let lanes = changes
            .into_iter()
            .map(|(id, changes)| {
                let found = known.get(&id);
                let live = found.is_some_and(|k| k.live);
                // What became of one that is gone is not known after its last record.
                let end = match live {
                    true => now,
                    false => found
                        .and_then(|k| k.ended_at)
                        .max(last.get(&id).and_then(|at| parse_time(at)))
                        .unwrap_or(from),
                };
                let spans = Spans::new(&changes, &gaps, from, until, end);
                let (worked, waited) = spans.times_ms();
                RecordedLane {
                    name: found.and_then(|k| k.name.clone()),
                    agent: found.and_then(|k| k.agent),
                    repo: found.and_then(|k| k.repo.clone()),
                    live,
                    changed: changes.iter().any(|(at, _)| *at >= from && *at < until),
                    worked_seconds: (worked / 1000) as u64,
                    waited_seconds: (waited / 1000) as u64,
                    left_out: spans.left_out,
                    spans: spans
                        .spans
                        .into_iter()
                        .map(|(from, to, state)| StateSpan { from, to, state })
                        .collect(),
                    id,
                }
            })
            .collect();
        let gaps = gaps
            .into_iter()
            .map(|(a, b)| (a.max(from), b.min(until)))
            .filter(|(a, b)| a < b)
            .collect();
        Ok(Recorded {
            lanes,
            gaps,
            states_since: since.as_deref().and_then(parse_time),
        })
    }
}
