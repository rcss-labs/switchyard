//! Usage per model: what each model cost, what its tokens were, which agents used it, and how it compares
//! with the period before. Same rules as `ModelUsage.swift` of the Mac app, so both show the same numbers.
//! No GTK and no I/O.

use crate::api_types::{UsageHistory, UsageSession, DELETED_AGENT};
use crate::usage::{model_label, Metric, NOT_AVAILABLE};
use chrono::{Duration, NaiveDate};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use switchyard_proto::{AgentKind, TokenUsage, UsageEntry};

/// What one agent used of one model.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentShare {
    pub id: String,
    pub name: String,
    pub cost: f64,
    pub tokens: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelDay {
    pub day: NaiveDate,
    pub cost: f64,
    pub tokens: u64,
}

/// What one model did in a period.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelUsage {
    /// The name on screen; dated versions of one model are one.
    pub name: String,
    /// The tool, when every agent that used the model ran in the same one.
    pub tool: Option<AgentKind>,
    /// None when no price is known for it.
    pub cost: Option<f64>,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub agents: Vec<AgentShare>,
    pub days: Vec<ModelDay>,
    /// The same length of time just before; None when nothing was recorded there.
    pub previous_cost: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelReport {
    pub models: Vec<ModelUsage>,
    pub previous_cost: Option<f64>,
    pub total_cost: f64,
    pub total_tokens: u64,
}

impl ModelUsage {
    pub fn all_tokens(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    /// Of everything the model read, how much came from the cache.
    pub fn cache_share(&self) -> Option<f64> {
        let read = self.input + self.cache_read + self.cache_write;
        (read > 0).then(|| self.cache_read as f64 / read as f64)
    }

    pub fn cost_per_agent(&self) -> Option<f64> {
        match (self.cost, self.agents.len()) {
            (Some(cost), n) if n > 0 => Some(cost / n as f64),
            _ => None,
        }
    }

    /// What a bar of this model is as high as: the cost or the tokens of the day.
    pub fn day_value(&self, day: &ModelDay, metric: Metric) -> f64 {
        match metric {
            Metric::Cost => day.cost,
            Metric::Tokens => day.tokens as f64,
        }
    }
}

fn all_tokens_of(usage: &TokenUsage) -> u64 {
    usage.input_tokens + usage.output_tokens + usage.cache_read_tokens + usage.cache_write_tokens
}

impl ModelReport {
    /// `history` covers the period and, when Core was asked for twice the days, the period before it, which
    /// is only compared with.
    pub fn new(history: &UsageHistory, days: u32) -> ModelReport {
        let first = history.to - Duration::days(i64::from(days.max(1)) - 1);
        let sessions: BTreeMap<&str, &UsageSession> = history
            .sessions
            .iter()
            .map(|s| (s.id.as_str(), s))
            .collect();
        let mut period = vec![];
        let mut day = first;
        while day <= history.to {
            period.push(day);
            day += Duration::days(1);
        }
        let (now, before): (Vec<&UsageEntry>, Vec<&UsageEntry>) =
            history.entries.iter().partition(|e| e.day >= first);
        let mut earlier: BTreeMap<String, f64> = BTreeMap::new();
        for entry in &before {
            *earlier.entry(label_of(entry)).or_default() += entry.usage.estimated_cost_usd;
        }
        let mut grouped: BTreeMap<String, Vec<&UsageEntry>> = BTreeMap::new();
        for entry in &now {
            grouped.entry(label_of(entry)).or_default().push(entry);
        }
        let mut models: Vec<ModelUsage> = grouped
            .into_iter()
            .map(|(name, entries)| {
                let sum = |pick: fn(&TokenUsage) -> u64| -> u64 {
                    entries.iter().map(|e| pick(&e.usage)).sum()
                };
                // A model without a price has no cost to show; zero would be a lie.
                let priced = entries.iter().any(|e| {
                    e.usage.unpriced_models.is_empty() || e.usage.estimated_cost_usd > 0.0
                });
                let mut per_agent: BTreeMap<&str, (f64, u64)> = BTreeMap::new();
                for e in &entries {
                    let slot = per_agent.entry(e.session_id.as_str()).or_default();
                    slot.0 += e.usage.estimated_cost_usd;
                    slot.1 += all_tokens_of(&e.usage);
                }
                let mut agents: Vec<AgentShare> = per_agent
                    .into_iter()
                    .map(|(id, (cost, tokens))| AgentShare {
                        id: id.to_string(),
                        name: sessions
                            .get(id)
                            .map_or_else(|| DELETED_AGENT.to_string(), |s| s.display_name()),
                        cost,
                        tokens,
                    })
                    .collect();
                // Biggest first; the id keeps equal costs in one order.
                agents.sort_by(|a, b| {
                    b.cost
                        .partial_cmp(&a.cost)
                        .unwrap_or(Ordering::Equal)
                        .then_with(|| a.id.cmp(&b.id))
                });
                let tools: BTreeSet<AgentKind> = entries
                    .iter()
                    .filter_map(|e| sessions.get(e.session_id.as_str()).and_then(|s| s.agent))
                    .collect();
                let tool = (tools.len() == 1)
                    .then(|| tools.into_iter().next())
                    .flatten();
                let days = period
                    .iter()
                    .map(|d| {
                        let of_day = entries.iter().filter(|e| e.day == *d);
                        let (cost, tokens) = of_day.fold((0.0, 0), |(c, t), e| {
                            (c + e.usage.estimated_cost_usd, t + all_tokens_of(&e.usage))
                        });
                        ModelDay {
                            day: *d,
                            cost,
                            tokens,
                        }
                    })
                    .collect();
                ModelUsage {
                    previous_cost: (!before.is_empty())
                        .then(|| earlier.get(&name).copied().unwrap_or(0.0)),
                    cost: priced.then(|| entries.iter().map(|e| e.usage.estimated_cost_usd).sum()),
                    input: sum(|u| u.input_tokens),
                    output: sum(|u| u.output_tokens),
                    cache_read: sum(|u| u.cache_read_tokens),
                    cache_write: sum(|u| u.cache_write_tokens),
                    name,
                    tool,
                    agents,
                    days,
                }
            })
            .collect();
        // Most expensive first, then by name.
        models.sort_by(|a, b| {
            b.cost
                .unwrap_or(0.0)
                .partial_cmp(&a.cost.unwrap_or(0.0))
                .unwrap_or(Ordering::Equal)
                .then_with(|| a.name.cmp(&b.name))
        });
        ModelReport {
            previous_cost: (!before.is_empty())
                .then(|| before.iter().map(|e| e.usage.estimated_cost_usd).sum()),
            total_cost: models.iter().map(|m| m.cost.unwrap_or(0.0)).sum(),
            total_tokens: models.iter().map(ModelUsage::all_tokens).sum(),
            models,
        }
    }

    pub fn model(&self, name: Option<&str>) -> Option<&ModelUsage> {
        self.models.iter().find(|m| Some(m.name.as_str()) == name)
    }

    /// Of everything the models read, how much came from the cache.
    pub fn cache_share(&self) -> Option<f64> {
        let read: u64 = self
            .models
            .iter()
            .map(|m| m.input + m.cache_read + m.cache_write)
            .sum();
        let cached: u64 = self.models.iter().map(|m| m.cache_read).sum();
        (read > 0).then(|| cached as f64 / read as f64)
    }
}

/// The name of the model an entry belongs to; an entry without a model is "Not available".
fn label_of(entry: &UsageEntry) -> String {
    entry
        .model
        .as_deref()
        .filter(|m| !m.is_empty())
        .map_or_else(|| NOT_AVAILABLE.to_string(), model_label)
}

/// What the chart of the Usage page is split by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    Model,
    Tool,
}

impl Split {
    pub const ALL: [Split; 2] = [Split::Model, Split::Tool];
    pub fn label(self) -> &'static str {
        match self {
            Split::Model => "By model",
            Split::Tool => "By tool",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Split::Model => "model",
            Split::Tool => "tool",
        }
    }
    pub fn from_name(name: &str) -> Option<Split> {
        Split::ALL.into_iter().find(|s| s.name() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelColumn {
    Model,
    PerDay,
    Cost,
    Share,
    NewInput,
    FromCache,
    ToCache,
    Output,
    Agents,
}

impl ModelColumn {
    pub fn title(self) -> &'static str {
        match self {
            ModelColumn::Model => "Model",
            ModelColumn::PerDay => "Per day",
            ModelColumn::Cost => "Cost",
            ModelColumn::Share => "Share",
            ModelColumn::NewInput => "New input",
            ModelColumn::FromCache => "From cache",
            ModelColumn::ToCache => "To cache",
            ModelColumn::Output => "Output",
            ModelColumn::Agents => "Agents",
        }
    }
    /// Pixels the column needs, the model's name at least.
    pub fn width(self) -> i32 {
        match self {
            ModelColumn::Model => 130,
            ModelColumn::PerDay => 84,
            ModelColumn::Cost => 72,
            ModelColumn::Share => 64,
            ModelColumn::NewInput => 92,
            ModelColumn::FromCache => 100,
            ModelColumn::ToCache => 88,
            ModelColumn::Output => 74,
            ModelColumn::Agents => 72,
        }
    }
}

/// The columns of the model list that fit `width` pixels, in their order, so the list never scrolls
/// sideways. The model, its cost and its share stay; the cache columns go first.
pub fn model_columns_for_width(width: i32) -> Vec<ModelColumn> {
    use ModelColumn::*;
    let mut kept = vec![Model, Cost, Share];
    let mut used: i32 = kept.iter().map(|c| c.width()).sum();
    for column in [PerDay, Agents, Output, NewInput, FromCache, ToCache] {
        if used + column.width() <= width {
            used += column.width();
            kept.push(column);
        }
    }
    [
        Model, PerDay, Cost, Share, NewInput, FromCache, ToCache, Output, Agents,
    ]
    .into_iter()
    .filter(|c| kept.contains(c))
    .collect()
}

/// "18% more than before", or "same as before"; None when there is nothing to compare with.
pub fn comparison(now: Option<f64>, before: Option<f64>) -> Option<String> {
    let (now, before) = (now?, before?);
    if before <= 0.0 {
        return None;
    }
    let change = ((now - before) / before * 100.0).round() as i64;
    Some(match change {
        0 => "same as before".to_string(),
        c => format!(
            "{}% {} than before",
            c.abs(),
            if c > 0 { "more" } else { "less" }
        ),
    })
}

/// "42%", or "Not available".
pub fn percent_text(share: Option<f64>) -> String {
    share.map_or_else(
        || NOT_AVAILABLE.to_string(),
        |s| format!("{}%", (s * 100.0).round() as i64),
    )
}

/// One colour per model, the same everywhere, as 0xRRGGBB. The colour follows the model, never its rank.
/// Checked for contrast and colour blindness in light and dark. None for any other model: it takes the
/// neutral colour of the graphs.
pub fn model_colour(name: &str) -> Option<u32> {
    match name {
        "Opus 5.5" => Some(0xD96500),
        "GPT-5 Codex" => Some(0x2F7FE0),
        "Sonnet 5.5" => Some(0x1F9D8B),
        "Haiku 5.5" => Some(0xA869D6),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::mockup_usage_history;
    use crate::usage::{last_days, UsageReport};
    use crate::viewmodel::format_tokens;

    fn today() -> NaiveDate {
        "2026-12-22".parse().unwrap()
    }

    /// 60 days: the 30 shown and the 30 before, as the Usage page asks for them.
    fn report() -> ModelReport {
        ModelReport::new(&mockup_usage_history(today(), 60), 30)
    }

    fn cents(value: Option<f64>) -> Option<i64> {
        value.map(|v| (v * 100.0).round() as i64)
    }

    #[test]
    fn the_models_of_the_mac_sample_cost_what_the_mac_app_shows() {
        let r = report();
        let seen: Vec<(&str, Option<i64>)> = r
            .models
            .iter()
            .map(|m| (m.name.as_str(), cents(m.cost)))
            .collect();
        assert_eq!(
            seen,
            [
                ("Opus 5.5", Some(4893)),
                ("GPT-5 Codex", Some(3522)),
                ("Sonnet 5.5", Some(2870)),
                ("Haiku 5.5", Some(415)),
            ]
        );
        assert_eq!(cents(Some(r.total_cost)), Some(11700));
        // The top figures of the page count tokens in and out, the models count the cache too.
        let history = mockup_usage_history(today(), 60);
        let shown = UsageReport::new(&last_days(&history, 30));
        assert_eq!(format_tokens(shown.totals.tokens.unwrap()), "27.1M");
        assert_eq!(cents(shown.totals.cost_usd), Some(11700));
        assert_eq!(percent_text(r.cache_share()), "81%");
    }

    #[test]
    fn the_first_half_is_only_compared_with() {
        let r = report();
        // 39% more than the 30 days before, 54% for Opus.
        let before = r.previous_cost.unwrap();
        assert_eq!(
            ((r.total_cost - before) / before * 100.0).round() as i64,
            39
        );
        let opus = &r.models[0];
        let before = opus.previous_cost.unwrap();
        assert_eq!(
            ((opus.cost.unwrap() - before) / before * 100.0).round() as i64,
            54
        );
        assert_eq!(opus.days.len(), 30, "only the days of the period are drawn");
        assert_eq!(opus.days.last().unwrap().day, today());
    }

    #[test]
    fn a_period_without_an_earlier_half_has_nothing_to_compare_with() {
        let r = ModelReport::new(&mockup_usage_history(today(), 30), 30);
        assert_eq!(r.previous_cost, None);
        assert!(r.models.iter().all(|m| m.previous_cost.is_none()));
    }

    #[test]
    fn what_the_tokens_of_a_model_were() {
        let r = report();
        let opus = &r.models[0];
        let all = opus.cache_read + opus.cache_write + opus.input + opus.output;
        let percent = |part: u64| (part as f64 / all as f64 * 100.0).round() as i64;
        assert_eq!(
            [
                percent(opus.cache_read),
                percent(opus.cache_write),
                percent(opus.input),
                percent(opus.output)
            ],
            [82, 7, 8, 2]
        );
        assert_eq!(format_tokens(opus.cache_read), "64.3M");
    }

    #[test]
    fn the_agents_of_a_model_are_ranked_by_cost() {
        let r = report();
        let opus = &r.models[0];
        assert_eq!(opus.agents.len(), 2);
        assert_eq!(opus.agents[0].name, "Move dev Mongo to DocumentDB");
        assert_eq!(
            cents(opus.cost.map(|c| c / opus.agents.len() as f64)),
            Some(2446)
        );
        assert_eq!(opus.tool, Some(AgentKind::Claude));
        // GPT-5 Codex was only used by Codex; Haiku only by Claude Code.
        assert_eq!(r.models[1].tool, Some(AgentKind::Codex));
    }

    #[test]
    fn what_the_work_cost_reads_like_the_mac_app() {
        let history = mockup_usage_history(today(), 60);
        let shown = UsageReport::new(&last_days(&history, 30));
        assert_eq!(
            shown.cost_facts(),
            [
                ("Average per day", "$3.90".to_string()),
                ("Cost per pull request", "$39.00".to_string()),
                ("Cost per hour worked", "$1.56".to_string()),
                ("Most expensive day", "19 Dec, $14.78".to_string()),
            ]
        );
    }

    fn entry(model: Option<&str>, unpriced: &[&str], cost: f64) -> UsageEntry {
        UsageEntry {
            day: today(),
            session_id: "s1".into(),
            model: model.map(str::to_string),
            usage: TokenUsage {
                input_tokens: 100,
                output_tokens: 10,
                estimated_cost_usd: cost,
                unpriced_models: unpriced.iter().map(|m| m.to_string()).collect(),
                ..Default::default()
            },
        }
    }

    fn history_of(entries: Vec<UsageEntry>) -> UsageHistory {
        UsageHistory {
            from: today(),
            to: today(),
            times_since: None,
            entries,
            sessions: vec![],
        }
    }

    #[test]
    fn a_model_without_a_price_or_a_name_has_no_cost_not_a_zero() {
        let r = ModelReport::new(
            &history_of(vec![
                entry(Some("claude-opus-5-5"), &[], 2.0),
                entry(Some("gpt-9-codex"), &["gpt-9-codex"], 0.0),
                entry(None, &["<unknown>"], 0.0),
            ]),
            1,
        );
        let cost_of = |name: &str| r.model(Some(name)).unwrap().cost;
        assert_eq!(cost_of("Opus 5.5"), Some(2.0));
        assert_eq!(cost_of("GPT-9 Codex"), None);
        assert_eq!(cost_of("Not available"), None);
        // Their tokens still count, and the total only adds what is known.
        assert_eq!(r.total_cost, 2.0);
        assert_eq!(r.total_tokens, 330);
    }

    #[test]
    fn dated_versions_of_one_model_are_one_model() {
        let r = ModelReport::new(
            &history_of(vec![
                entry(Some("claude-sonnet-4-20250514"), &[], 1.0),
                entry(Some("claude-sonnet-4"), &[], 0.5),
            ]),
            1,
        );
        assert_eq!(r.models.len(), 1);
        assert_eq!(r.models[0].name, "Sonnet 4");
        assert_eq!(r.models[0].cost, Some(1.5));
    }

    #[test]
    fn a_colour_follows_the_model_and_other_models_have_none() {
        assert_eq!(model_colour("Opus 5.5"), Some(0xD96500));
        assert_eq!(model_colour("GPT-5 Codex"), Some(0x2F7FE0));
        assert_eq!(model_colour("Sonnet 5.5"), Some(0x1F9D8B));
        assert_eq!(model_colour("Haiku 5.5"), Some(0xA869D6));
        assert_eq!(model_colour("Mistral Large"), None);
    }

    #[test]
    fn a_narrow_list_keeps_the_model_its_cost_and_its_share_and_loses_the_cache_columns_first() {
        assert_eq!(model_columns_for_width(1400).len(), 9);
        for width in [100, 300, 450, 650, 800, 1000] {
            let c = model_columns_for_width(width);
            assert!(
                c.contains(&ModelColumn::Model)
                    && c.contains(&ModelColumn::Cost)
                    && c.contains(&ModelColumn::Share)
            );
            assert!(c.len() >= model_columns_for_width(width - 50).len());
            assert!(c.iter().map(|c| c.width()).sum::<i32>() <= width.max(270));
        }
        let small = model_columns_for_width(650);
        assert!(!small.contains(&ModelColumn::ToCache));
        assert_eq!(small[0], ModelColumn::Model);
    }

    #[test]
    fn the_split_round_trips_by_name() {
        for split in Split::ALL {
            assert_eq!(Split::from_name(split.name()), Some(split));
        }
        assert_eq!(Split::Model.label(), "By model");
    }

    #[test]
    fn the_comparison_reads_as_more_less_or_the_same() {
        assert_eq!(
            comparison(Some(117.0), Some(84.2)).unwrap(),
            "39% more than before"
        );
        assert_eq!(
            comparison(Some(50.0), Some(100.0)).unwrap(),
            "50% less than before"
        );
        assert_eq!(
            comparison(Some(10.0), Some(10.0)).unwrap(),
            "same as before"
        );
        assert_eq!(comparison(Some(10.0), Some(0.0)), None);
        assert_eq!(comparison(Some(10.0), None), None);
    }
}
