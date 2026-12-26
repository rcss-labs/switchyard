//! What telemetry reads: the usage of each agent and model over all days.

use super::*;

/// What one agent used with one model, all days together.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageOfModel {
    pub session_id: String,
    pub model: String,
    pub usage: TokenUsage,
}

impl Store {
    /// One row for each agent and model, in that order. A day recorded without models counts for
    /// the model `<unknown>`; `unpriced_models` is left empty. A read only.
    pub fn usage_by_agent_and_model(&self) -> Result<Vec<UsageOfModel>> {
        // The reader, so that a long history does not hold up writers.
        let conn = match &self.reader {
            Some(reader) => reader.lock().unwrap_or_else(|e| e.into_inner()),
            None => self.conn(),
        };
        // The key of usage_models starts with (session_id, day), which serves NOT EXISTS.
        let mut stmt = conn.prepare_cached(
            "SELECT session_id, model, SUM(input_tokens), SUM(output_tokens),
                    SUM(cache_read_tokens), SUM(cache_write_tokens), SUM(estimated_cost_usd)
             FROM (
                SELECT session_id, model, input_tokens, output_tokens, cache_read_tokens,
                       cache_write_tokens, estimated_cost_usd
                FROM usage_models
                UNION ALL
                SELECT session_id, '<unknown>', input_tokens, output_tokens, cache_read_tokens,
                       cache_write_tokens, estimated_cost_usd
                FROM usage AS u
                WHERE NOT EXISTS (SELECT 1 FROM usage_models AS m
                                  WHERE m.session_id = u.session_id AND m.day = u.day))
             GROUP BY session_id, model
             ORDER BY session_id, model",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(UsageOfModel {
                session_id: r.get(0)?,
                model: r.get(1)?,
                usage: TokenUsage {
                    input_tokens: r.get::<_, i64>(2)? as u64,
                    output_tokens: r.get::<_, i64>(3)? as u64,
                    cache_read_tokens: r.get::<_, i64>(4)? as u64,
                    cache_write_tokens: r.get::<_, i64>(5)? as u64,
                    // SQLite gives NULL for a sum that is no number.
                    estimated_cost_usd: r.get::<_, Option<f64>>(6)?.unwrap_or_default(),
                    unpriced_models: Vec::new(),
                },
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}
