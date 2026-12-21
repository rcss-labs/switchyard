//! Token usage from the agents' own session logs.
//!
//! Claude Code transcripts (`~/.claude/projects/**/*.jsonl`): `assistant`
//! lines carry `message.id`, `requestId`, `message.model` and `message.usage`
//! (`input_tokens`, `output_tokens`, `cache_read_input_tokens`,
//! `cache_creation_input_tokens`). One API response can be logged several
//! times while streaming, so the last line per (message id, request id) wins.
//!
//! Codex sessions (`~/.codex/sessions/**/*.jsonl`): `event_msg` lines with
//! `payload.type == "token_count"` carry cumulative
//! `payload.info.total_token_usage`; `turn_context` lines carry the model.
//! Codex `input_tokens` includes cached tokens, which are split out here.
//!
//! Cost is estimated only for models in the `PriceTable`; an unknown model
//! contributes tokens but zero cost.

use crate::error::IntakeError;
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use switchyard_proto::model::TokenUsage;

/// USD per million tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelPrice {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}

#[derive(Debug, Clone)]
pub struct PriceTable {
    /// (model name prefix, price). The longest matching prefix wins.
    entries: Vec<(String, ModelPrice)>,
}

impl PriceTable {
    pub fn new(entries: Vec<(String, ModelPrice)>) -> Self {
        Self { entries }
    }

    /// Published list prices known when this was written. Models that are
    /// not listed, including newer ones, are reported with zero cost.
    pub fn builtin() -> Self {
        let p = |input, output, cache_read, cache_write| ModelPrice {
            input,
            output,
            cache_read,
            cache_write,
        };
        Self::new(
            [
                ("claude-opus-4-1", p(15.0, 75.0, 1.5, 18.75)),
                ("claude-opus-4-0", p(15.0, 75.0, 1.5, 18.75)),
                ("claude-opus-4-5", p(5.0, 25.0, 0.5, 6.25)),
                ("claude-sonnet-4", p(3.0, 15.0, 0.3, 3.75)),
                ("claude-haiku-4-5", p(1.0, 5.0, 0.1, 1.25)),
                ("gpt-5", p(1.25, 10.0, 0.125, 0.0)),
            ]
            .into_iter()
            .map(|(name, price)| (name.to_string(), price))
            .collect(),
        )
    }

    pub fn lookup(&self, model: &str) -> Option<ModelPrice> {
        self.entries
            .iter()
            .filter(|(prefix, _)| model.starts_with(prefix.as_str()))
            .max_by_key(|(prefix, _)| prefix.len())
            .map(|(_, price)| *price)
    }
}

fn cost(prices: &PriceTable, model: Option<&str>, usage: &TokenUsage) -> f64 {
    let Some(price) = model.and_then(|m| prices.lookup(m)) else {
        return 0.0;
    };
    (usage.input_tokens as f64 * price.input
        + usage.output_tokens as f64 * price.output
        + usage.cache_read_tokens as f64 * price.cache_read
        + usage.cache_write_tokens as f64 * price.cache_write)
        / 1_000_000.0
}

fn field(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

fn timestamp(line: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(line["timestamp"].as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn in_day(line: &Value, day: Option<NaiveDate>) -> bool {
    match day {
        None => true,
        Some(day) => timestamp(line).is_some_and(|t| t.date_naive() == day),
    }
}

pub fn add_usage(total: &mut TokenUsage, other: &TokenUsage) {
    total.input_tokens += other.input_tokens;
    total.output_tokens += other.output_tokens;
    total.cache_read_tokens += other.cache_read_tokens;
    total.cache_write_tokens += other.cache_write_tokens;
    total.estimated_cost_usd += other.estimated_cost_usd;
}

/// Sums a Claude Code transcript. `day` keeps only lines stamped on that UTC day.
/// Malformed lines are skipped.
pub fn parse_claude_transcript(
    text: &str,
    day: Option<NaiveDate>,
    prices: &PriceTable,
) -> TokenUsage {
    // key -> (model, usage); the last line for a key replaces earlier ones.
    let mut responses: HashMap<String, (Option<String>, TokenUsage)> = HashMap::new();
    let mut order = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let Ok(line) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        if line["type"].as_str() != Some("assistant") || !in_day(&line, day) {
            continue;
        }
        let usage = &line["message"]["usage"];
        if !usage.is_object() {
            continue;
        }
        let key = match (line["message"]["id"].as_str(), line["requestId"].as_str()) {
            (Some(id), request) => format!("{id}/{}", request.unwrap_or("")),
            // No id: count each line on its own.
            (None, _) => format!("line-{index}"),
        };
        let tokens = TokenUsage {
            input_tokens: field(usage, "input_tokens"),
            output_tokens: field(usage, "output_tokens"),
            cache_read_tokens: field(usage, "cache_read_input_tokens"),
            cache_write_tokens: field(usage, "cache_creation_input_tokens"),
            estimated_cost_usd: 0.0,
        };
        let model = line["message"]["model"].as_str().map(str::to_string);
        if responses.insert(key.clone(), (model, tokens)).is_none() {
            order.push(key);
        }
    }
    let mut total = TokenUsage::default();
    for key in order {
        let (model, mut usage) = responses.remove(&key).expect("key was recorded");
        usage.estimated_cost_usd = cost(prices, model.as_deref(), &usage);
        add_usage(&mut total, &usage);
    }
    total
}

fn codex_totals(info: &Value) -> TokenUsage {
    let cached = field(info, "cached_input_tokens");
    TokenUsage {
        input_tokens: field(info, "input_tokens").saturating_sub(cached),
        output_tokens: field(info, "output_tokens"),
        cache_read_tokens: cached,
        cache_write_tokens: field(info, "cache_write_input_tokens"),
        estimated_cost_usd: 0.0,
    }
}

fn subtract(a: &TokenUsage, b: &TokenUsage) -> TokenUsage {
    TokenUsage {
        input_tokens: a.input_tokens.saturating_sub(b.input_tokens),
        output_tokens: a.output_tokens.saturating_sub(b.output_tokens),
        cache_read_tokens: a.cache_read_tokens.saturating_sub(b.cache_read_tokens),
        cache_write_tokens: a.cache_write_tokens.saturating_sub(b.cache_write_tokens),
        estimated_cost_usd: 0.0,
    }
}

/// Reads a Codex session log. Its counters are cumulative, so the result is
/// the last total in the day minus the last total before it. The whole usage
/// is priced at the last model seen in the file.
pub fn parse_codex_session(text: &str, day: Option<NaiveDate>, prices: &PriceTable) -> TokenUsage {
    let mut model: Option<String> = None;
    let mut before_day = TokenUsage::default();
    let mut last_in_day: Option<TokenUsage> = None;
    for raw in text.lines() {
        let Ok(line) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        match line["type"].as_str() {
            Some("turn_context") => {
                if let Some(name) = line["payload"]["model"].as_str() {
                    model = Some(name.to_string());
                }
            }
            Some("event_msg") if line["payload"]["type"].as_str() == Some("token_count") => {
                let info = &line["payload"]["info"]["total_token_usage"];
                if !info.is_object() {
                    continue;
                }
                let totals = codex_totals(info);
                match day {
                    None => last_in_day = Some(totals),
                    Some(day) => match timestamp(&line).map(|t| t.date_naive()) {
                        Some(d) if d == day => last_in_day = Some(totals),
                        Some(d) if d < day => before_day = totals,
                        _ => {}
                    },
                }
            }
            _ => {}
        }
    }
    let mut usage = last_in_day
        .map(|last| subtract(&last, &before_day))
        .unwrap_or_default();
    usage.estimated_cost_usd = cost(prices, model.as_deref(), &usage);
    usage
}

pub fn parse_claude_file(
    path: &Path,
    day: Option<NaiveDate>,
    prices: &PriceTable,
) -> Result<TokenUsage, IntakeError> {
    Ok(parse_claude_transcript(
        &std::fs::read_to_string(path)?,
        day,
        prices,
    ))
}

pub fn parse_codex_file(
    path: &Path,
    day: Option<NaiveDate>,
    prices: &PriceTable,
) -> Result<TokenUsage, IntakeError> {
    Ok(parse_codex_session(
        &std::fs::read_to_string(path)?,
        day,
        prices,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn assistant(id: &str, req: &str, model: &str, ts: &str, input: u64, output: u64) -> String {
        json!({
            "type": "assistant", "timestamp": ts, "requestId": req,
            "message": {"id": id, "model": model, "usage": {
                "input_tokens": input, "output_tokens": output,
                "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 200}}
        })
        .to_string()
    }

    #[test]
    fn claude_streaming_duplicates_count_once_using_last_line() {
        let text = [
            assistant(
                "m1",
                "r1",
                "claude-sonnet-4-5",
                "2026-03-04T10:00:00Z",
                100,
                5,
            ),
            assistant(
                "m1",
                "r1",
                "claude-sonnet-4-5",
                "2026-03-04T10:00:01Z",
                100,
                50,
            ),
            assistant(
                "m2",
                "r2",
                "claude-sonnet-4-5",
                "2026-03-04T10:00:02Z",
                10,
                20,
            ),
            "not json".to_string(),
            json!({"type": "user", "message": {"usage": {"input_tokens": 999}}}).to_string(),
        ]
        .join("\n");
        let usage = parse_claude_transcript(&text, None, &PriceTable::builtin());
        assert_eq!(usage.input_tokens, 110);
        assert_eq!(usage.output_tokens, 70);
        assert_eq!(usage.cache_read_tokens, 2000);
        assert_eq!(usage.cache_write_tokens, 400);
        // sonnet-4: 3/15/0.3/3.75 per Mtok
        let expected = (110.0 * 3.0 + 70.0 * 15.0 + 2000.0 * 0.3 + 400.0 * 3.75) / 1e6;
        assert!((usage.estimated_cost_usd - expected).abs() < 1e-9);
    }

    #[test]
    fn unknown_model_has_tokens_but_zero_cost() {
        let text = assistant(
            "m1",
            "r1",
            "claude-mystery-9",
            "2026-03-04T10:00:00Z",
            100,
            50,
        );
        let usage = parse_claude_transcript(&text, None, &PriceTable::builtin());
        assert_eq!(usage.input_tokens, 100);
        assert_eq!(usage.estimated_cost_usd, 0.0);
    }

    #[test]
    fn claude_day_filter_keeps_only_that_day() {
        let text = [
            assistant(
                "m1",
                "r1",
                "claude-sonnet-4-5",
                "2026-03-03T23:59:00Z",
                100,
                1,
            ),
            assistant(
                "m2",
                "r2",
                "claude-sonnet-4-5",
                "2026-03-04T00:01:00Z",
                7,
                1,
            ),
        ]
        .join("\n");
        let day = NaiveDate::from_ymd_opt(2026, 3, 4);
        assert_eq!(
            parse_claude_transcript(&text, day, &PriceTable::builtin()).input_tokens,
            7
        );
    }

    #[test]
    fn price_lookup_prefers_longest_prefix() {
        let table = PriceTable::new(vec![
            (
                "m".into(),
                ModelPrice {
                    input: 1.0,
                    output: 1.0,
                    cache_read: 0.0,
                    cache_write: 0.0,
                },
            ),
            (
                "model-x".into(),
                ModelPrice {
                    input: 2.0,
                    output: 2.0,
                    cache_read: 0.0,
                    cache_write: 0.0,
                },
            ),
        ]);
        assert_eq!(table.lookup("model-x-1").unwrap().input, 2.0);
        assert!(table.lookup("zzz").is_none());
    }

    fn codex_event(ts: &str, input: u64, cached: u64, output: u64) -> String {
        json!({"type": "event_msg", "timestamp": ts, "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": input, "cached_input_tokens": cached,
                "output_tokens": output, "reasoning_output_tokens": 3, "total_tokens": input + output}}}})
        .to_string()
    }

    #[test]
    fn codex_uses_last_cumulative_total_and_splits_cached_input() {
        let text = [
            json!({"type": "turn_context", "payload": {"model": "gpt-5-codex"}}).to_string(),
            codex_event("2026-03-04T10:00:00Z", 1000, 400, 50),
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": null}})
                .to_string(),
            codex_event("2026-03-04T10:05:00Z", 3000, 1000, 200),
        ]
        .join("\n");
        let usage = parse_codex_session(&text, None, &PriceTable::builtin());
        assert_eq!(usage.input_tokens, 2000);
        assert_eq!(usage.cache_read_tokens, 1000);
        assert_eq!(usage.output_tokens, 200);
        let expected = (2000.0 * 1.25 + 200.0 * 10.0 + 1000.0 * 0.125) / 1e6;
        assert!((usage.estimated_cost_usd - expected).abs() < 1e-9);
    }

    #[test]
    fn codex_day_filter_subtracts_earlier_totals() {
        let text = [
            codex_event("2026-03-03T10:00:00Z", 1000, 0, 100),
            codex_event("2026-03-04T10:00:00Z", 1500, 0, 160),
        ]
        .join("\n");
        let usage = parse_codex_session(
            &text,
            NaiveDate::from_ymd_opt(2026, 3, 4),
            &PriceTable::builtin(),
        );
        assert_eq!((usage.input_tokens, usage.output_tokens), (500, 60));
        assert_eq!(usage.estimated_cost_usd, 0.0, "no model seen means no cost");
    }

    #[test]
    fn missing_file_is_an_io_error() {
        let err = parse_claude_file(
            Path::new("/nonexistent/x.jsonl"),
            None,
            &PriceTable::builtin(),
        );
        assert!(matches!(err, Err(IntakeError::Io(_))));
    }
}
