//! What telemetry reads: the usage of each agent and model over all days.

use super::*;

/// What one agent used with one model, all days together.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageOfModel {
    pub session_id: String,
    pub model: String,
    /// The engine; for rows from before it was recorded, what the history keeps. None: not known.
    pub agent: Option<AgentKind>,
    /// `estimated_cost_usd` is NaN when the database has no number for the sum.
    pub usage: TokenUsage,
}

impl Store {
    /// One row for each agent, engine and model, ordered by agent and model. A day recorded without models counts for
    /// the model `<unknown>`; `unpriced_models` is left empty. A read only.
    pub fn usage_by_agent_and_model(&self) -> Result<Vec<UsageOfModel>> {
        // A long history does not hold up writers.
        let conn = self.reading();
        // The key of usage_models starts with (session_id, day, agent), which serves NOT EXISTS.
        let mut stmt = conn.prepare_cached(
            "SELECT q.session_id, q.model, q.input, q.output, q.read, q.write, q.cost,
                    COALESCE(NULLIF(q.agent, ''), h.agent) AS engine
             FROM (
                SELECT session_id, model, agent, SUM(input_tokens) AS input,
                       SUM(output_tokens) AS output, SUM(cache_read_tokens) AS read,
                       SUM(cache_write_tokens) AS write, SUM(estimated_cost_usd) AS cost
                FROM (
                    SELECT session_id, model, agent, input_tokens, output_tokens, cache_read_tokens,
                           cache_write_tokens, estimated_cost_usd
                    FROM usage_models
                    UNION ALL
                    SELECT session_id, '<unknown>', agent, input_tokens, output_tokens,
                           cache_read_tokens, cache_write_tokens, estimated_cost_usd
                    FROM usage AS u
                    WHERE NOT EXISTS (SELECT 1 FROM usage_models AS m
                                      WHERE m.session_id = u.session_id AND m.day = u.day
                                        AND m.agent = u.agent))
                GROUP BY session_id, model, agent) AS q
             LEFT JOIN session_history AS h ON h.session_id = q.session_id
             ORDER BY q.session_id, q.model, engine",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(UsageOfModel {
                session_id: r.get(0)?,
                model: r.get(1)?,
                agent: r
                    .get::<_, Option<String>>(7)?
                    .and_then(|word| history::parse_wire(&word)),
                usage: TokenUsage {
                    input_tokens: r.get::<_, i64>(2)? as u64,
                    output_tokens: r.get::<_, i64>(3)? as u64,
                    cache_read_tokens: r.get::<_, i64>(4)? as u64,
                    cache_write_tokens: r.get::<_, i64>(5)? as u64,
                    // SQLite gives NULL for a sum that is no number.
                    estimated_cost_usd: r.get::<_, Option<f64>>(6)?.unwrap_or(f64::NAN),
                    unpriced_models: Vec::new(),
                },
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}
