//! The last totals an agent reported of a conversation, and what they grew by.

use super::{Result, Store};
use chrono::NaiveDate;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use switchyard_proto::AgentKind;

/// Kept as it is reported.
pub type Totals = switchyard_proto::UsageTotals;

/// In place of a conversation: the owner was told of the hosted model. No conversation is empty.
const HOSTED_MODEL: &str = "";

fn seen(conn: &Connection, session_id: &str, conversation_id: &str) -> Result<Option<Totals>> {
    let data: Option<String> = conn
        .query_row(
            "SELECT data FROM agent_usage_seen WHERE session_id = ?1 AND conversation_id = ?2",
            [session_id, conversation_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(data.map(|d| serde_json::from_str(&d)).transpose()?)
}

fn put(conn: &Connection, session_id: &str, totals: &Totals) -> Result<()> {
    conn.execute(
        "INSERT INTO agent_usage_seen (session_id, conversation_id, data) VALUES (?1, ?2, ?3)
         ON CONFLICT(session_id, conversation_id) DO UPDATE SET data = excluded.data",
        params![
            session_id,
            totals.conversation_id,
            serde_json::to_string(totals)?
        ],
    )?;
    Ok(())
}

/// The totals are another program's word: figures beyond any real one would end the sums.
fn capped(totals: &Totals) -> Totals {
    const TOKENS: u64 = 1_000_000_000_000_000;
    const COST: f64 = 1e9;
    let cost = |c: f64| match c.is_finite() {
        true => c.clamp(0.0, COST),
        false => 0.0,
    };
    Totals {
        input_tokens: totals.input_tokens.min(TOKENS),
        output_tokens: totals.output_tokens.min(TOKENS),
        cache_read_tokens: totals.cache_read_tokens.min(TOKENS),
        cache_write_tokens: totals.cache_write_tokens.min(TOKENS),
        cost_usd: totals.cost_usd.map(cost),
        ..totals.clone()
    }
}

/// What the totals grew by: input, output, cache read, cache write and cost. `None` when one of
/// the token totals went down.
fn growth(before: &Totals, now: &Totals) -> Option<([u64; 4], f64)> {
    let cost = now
        .cost_usd
        .map_or(0.0, |c| c - before.cost_usd.unwrap_or(0.0));
    Some((
        [
            now.input_tokens.checked_sub(before.input_tokens)?,
            now.output_tokens.checked_sub(before.output_tokens)?,
            now.cache_read_tokens
                .checked_sub(before.cache_read_tokens)?,
            now.cache_write_tokens
                .checked_sub(before.cache_write_tokens)?,
        ],
        cost.max(0.0),
    ))
}

impl Store {
    pub fn usage_seen(&self, session_id: &str, conversation_id: &str) -> Result<Option<Totals>> {
        seen(&self.conn(), session_id, conversation_id)
    }

    /// The conversation is that of `totals`.
    pub fn set_usage_seen(&self, session_id: &str, totals: &Totals) -> Result<()> {
        put(&self.conn(), session_id, totals)
    }

    /// Adds what the totals grew by since the last of their conversation to the day and the model
    /// they name, and keeps them, in one step. Totals that went down are a new base and add
    /// nothing.
    pub fn count_usage(
        &self,
        session_id: &str,
        agent: AgentKind,
        day: NaiveDate,
        totals: &Totals,
    ) -> Result<()> {
        let totals = &capped(totals);
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before = seen(&tx, session_id, &totals.conversation_id)?.unwrap_or_default();
        let grown = growth(&before, totals);
        let mut kept = totals.clone();
        // A report without a cost says nothing about it.
        if grown.is_some() {
            kept.cost_usd = totals.cost_usd.or(before.cost_usd);
        }
        put(&tx, session_id, &kept)?;
        if let Some(([input, output, read, write], cost)) = grown {
            if input | output | read | write > 0 || cost > 0.0 {
                let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
                let day = day.to_string();
                let agent = super::enum_text(&agent);
                tx.execute(
                    "INSERT INTO usage (session_id, day, input_tokens, output_tokens,
                        cache_read_tokens, cache_write_tokens, estimated_cost_usd, unpriced_models, agent)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, '[]', ?8)
                     ON CONFLICT(session_id, day, agent) DO UPDATE SET
                       input_tokens = input_tokens + excluded.input_tokens,
                       output_tokens = output_tokens + excluded.output_tokens,
                       cache_read_tokens = cache_read_tokens + excluded.cache_read_tokens,
                       cache_write_tokens = cache_write_tokens + excluded.cache_write_tokens,
                       estimated_cost_usd = estimated_cost_usd + excluded.estimated_cost_usd",
                    params![
                        session_id,
                        day,
                        n(input),
                        n(output),
                        n(read),
                        n(write),
                        cost,
                        agent
                    ],
                )?;
                tx.execute(
                    "INSERT INTO usage_models (session_id, day, model, input_tokens, output_tokens,
                        cache_read_tokens, cache_write_tokens, estimated_cost_usd, unpriced_models, agent)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, '[]', ?9)
                     ON CONFLICT(session_id, day, agent, model) DO UPDATE SET
                       input_tokens = input_tokens + excluded.input_tokens,
                       output_tokens = output_tokens + excluded.output_tokens,
                       cache_read_tokens = cache_read_tokens + excluded.cache_read_tokens,
                       cache_write_tokens = cache_write_tokens + excluded.cache_write_tokens,
                       estimated_cost_usd = estimated_cost_usd + excluded.estimated_cost_usd",
                    params![
                        session_id,
                        day,
                        totals.model,
                        n(input),
                        n(output),
                        n(read),
                        n(write),
                        cost,
                        agent
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// True the first time it is asked about a session, also after a restart.
    pub fn first_hosted_model(&self, session_id: &str) -> Result<bool> {
        let added = self.conn().execute(
            "INSERT OR IGNORE INTO agent_usage_seen (session_id, conversation_id, data)
             VALUES (?1, ?2, '')",
            [session_id, HOSTED_MODEL],
        )?;
        Ok(added > 0)
    }
}
