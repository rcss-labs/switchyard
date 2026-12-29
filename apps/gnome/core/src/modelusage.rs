//! Usage per model: what each model cost, what its tokens were, which agents used it, and how it compares
//! with the period before. Same rules as `ModelUsage.swift` of the Mac app, so both show the same numbers.
//! No GTK and no I/O.

use crate::agent_kinds::Kind;
use crate::api_types::{UsageHistory, UsageSession, DELETED_AGENT};
use crate::usage::engine_of;
use crate::usage::{known_model, model_label, Metric, NOT_AVAILABLE};
use chrono::{Duration, NaiveDate};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use switchyard_proto::{TokenUsage, UsageEntry};

/// What one agent used of one model.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentShare {
    pub id: String,
    pub name: String,
    /// None when no price is known for what this agent ran: unknown, never zero.
    pub cost: Option<f64>,
    /// Input and output, as everywhere else on the screen.
    pub tokens: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelDay {
    pub day: NaiveDate,
    /// 0 on a day without entries, and for a model without a price.
    pub cost: f64,
    /// Input and output.
    pub tokens: u64,
}

/// What one model did in a period.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelUsage {
    /// The name on screen; dated versions of one model are one.
    pub name: String,
    /// The tool, when every agent that used the model ran in the same one.
    pub tool: Option<Kind>,
    /// More than one tool used it.
    pub used_by_both_tools: bool,
    /// None when no price is known for it.
    pub cost: Option<f64>,
    /// Part of what it did could not be priced, so the real cost is higher.
    pub cost_is_lower_bound: bool,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub agents: Vec<AgentShare>,
    pub days: Vec<ModelDay>,
    /// The same length of time just before; None when it did nothing then, or when part of it could not be
    /// priced.
    pub previous_cost: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelReport {
    pub models: Vec<ModelUsage>,
    /// What all models cost in the period before; None when nothing was recorded then, or when part of it
    /// could not be priced.
    pub previous_cost: Option<f64>,
    /// Of the models that have a price.
    pub total_cost: f64,
    /// Input and output.
    pub total_tokens: u64,
    /// The colour of each model, by name: see `colours_for`.
    pub colours: Vec<(String, u32)>,
}

impl ModelUsage {
    /// Input and output: what the rest of the screen calls tokens.
    pub fn tokens(&self) -> u64 {
        self.input + self.output
    }

    /// The cost with its caveat: "at least $3.00" when part of it had no price; None without any price.
    pub fn cost_text(&self) -> Option<String> {
        self.cost.map(|c| {
            format!(
                "{}{}",
                if self.cost_is_lower_bound {
                    "at least "
                } else {
                    ""
                },
                crate::viewmodel::format_cost(c)
            )
        })
    }

    /// How the cost compares with the period before; nothing when part of it had no price, then or now.
    pub fn comparison_text(&self) -> Option<String> {
        if self.cost_is_lower_bound {
            return None;
        }
        comparison(self.cost, self.previous_cost)
    }

    /// The same for a narrow column: "$3.00+".
    pub fn cost_text_short(&self) -> Option<String> {
        self.cost.map(|c| {
            format!(
                "{}{}",
                crate::viewmodel::format_cost(c),
                if self.cost_is_lower_bound { "+" } else { "" }
            )
        })
    }

    /// Everything it was given or wrote, cache included.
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

/// Input and output of an entry.
fn tokens_of(usage: &TokenUsage) -> u64 {
    usage.input_tokens + usage.output_tokens
}

/// An entry of a model without a price says nothing about cost; its tokens are still real.
fn cost_known(entry: &UsageEntry) -> bool {
    entry.usage.unpriced_models.is_empty() || entry.usage.estimated_cost_usd > 0.0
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
        // The cost of the period before counts only when all of it could be priced and something was spent.
        let earlier_of = |entries: &[&UsageEntry]| -> Option<f64> {
            if entries.is_empty() || !entries.iter().all(|e| cost_known(e)) {
                return None;
            }
            let total: f64 = entries.iter().map(|e| e.usage.estimated_cost_usd).sum();
            (total > 0.0).then_some(total)
        };
        let mut before_by_model: BTreeMap<String, Vec<&UsageEntry>> = BTreeMap::new();
        for entry in &before {
            before_by_model
                .entry(label_of(entry))
                .or_default()
                .push(entry);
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
                let known = entries.iter().filter(|e| cost_known(e)).count();
                let priced = known > 0;
                let mut per_agent: BTreeMap<&str, (Option<f64>, u64)> = BTreeMap::new();
                for e in &entries {
                    let slot = per_agent.entry(e.session_id.as_str()).or_default();
                    if cost_known(e) {
                        *slot.0.get_or_insert(0.0) += e.usage.estimated_cost_usd;
                    }
                    slot.1 += tokens_of(&e.usage);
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
                        .unwrap_or(0.0)
                        .partial_cmp(&a.cost.unwrap_or(0.0))
                        .unwrap_or(Ordering::Equal)
                        .then_with(|| a.id.cmp(&b.id))
                });
                let tools: BTreeSet<Kind> = entries
                    .iter()
                    .filter_map(|e| engine_of(e, sessions.get(e.session_id.as_str()).copied()))
                    .collect();
                let tools_count = tools.len();
                let tool = (tools.len() == 1)
                    .then(|| tools.into_iter().next())
                    .flatten();
                let days = period
                    .iter()
                    .map(|d| {
                        let of_day = entries.iter().filter(|e| e.day == *d);
                        let (cost, tokens) = of_day.fold((0.0, 0), |(c, t), e| {
                            (
                                c + if cost_known(e) {
                                    e.usage.estimated_cost_usd
                                } else {
                                    0.0
                                },
                                t + tokens_of(&e.usage),
                            )
                        });
                        ModelDay {
                            day: *d,
                            cost,
                            tokens,
                        }
                    })
                    .collect();
                ModelUsage {
                    previous_cost: before_by_model.get(&name).and_then(|e| earlier_of(e)),
                    used_by_both_tools: tools_count > 1,
                    cost_is_lower_bound: priced && known < entries.len(),
                    cost: priced.then(|| {
                        entries
                            .iter()
                            .filter(|e| cost_known(e))
                            .map(|e| e.usage.estimated_cost_usd)
                            .sum()
                    }),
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
        // Most expensive first, then the one with more tokens, then by name.
        models.sort_by(|a, b| {
            b.cost
                .unwrap_or(0.0)
                .partial_cmp(&a.cost.unwrap_or(0.0))
                .unwrap_or(Ordering::Equal)
                .then_with(|| b.tokens().cmp(&a.tokens()))
                .then_with(|| a.name.cmp(&b.name))
        });
        ModelReport {
            colours: colours_for(models.iter().map(|m| m.name.as_str())),
            previous_cost: earlier_of(&before),
            total_cost: models.iter().map(|m| m.cost.unwrap_or(0.0)).sum(),
            total_tokens: models.iter().map(ModelUsage::tokens).sum(),
            models,
        }
    }

    /// The colour of a model as 0xRRGGBB; None is the grey of "Not available" and of models that got no colour.
    pub fn colour(&self, name: &str) -> Option<u32> {
        self.colours
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, c)| *c)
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
    known_model(&entry.model).map_or_else(|| NOT_AVAILABLE.to_string(), model_label)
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
            ModelColumn::Model => 104,
            ModelColumn::PerDay => 64,
            ModelColumn::Cost => 72,
            ModelColumn::Share => 60,
            ModelColumn::NewInput => 84,
            ModelColumn::FromCache => 90,
            ModelColumn::ToCache => 76,
            ModelColumn::Output => 68,
            ModelColumn::Agents => 62,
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

const FAMILY_COLOURS: [(&str, u32); 4] = [
    ("opus", 0xD96500),
    ("gpt", 0x2F7FE0),
    ("sonnet", 0x1F9D8B),
    ("haiku", 0xA869D6),
];
const SPARE_COLOURS: [u32; 2] = [0xC2477F, 0x6B7A1F];

/// One colour per model, the same in the chart, the list and the details, as the Mac app (ModelPalette).
/// `names` are in the order of the list, the costliest first: that one takes the colour of its family
/// (Opus orange, GPT blue, Sonnet teal, Haiku purple); a second model of the same family and any other
/// model take a spare colour while there are any, then none (grey). "Not available" is always grey.
pub fn colours_for<'a>(names: impl Iterator<Item = &'a str>) -> Vec<(String, u32)> {
    let mut taken = vec![];
    let mut families_used = [false; 4];
    let mut spare = 0;
    for name in names.filter(|n| *n != NOT_AVAILABLE) {
        let lower = name.to_lowercase();
        let family = FAMILY_COLOURS
            .iter()
            .position(|(f, _)| lower.contains(f))
            .filter(|i| !families_used[*i]);
        if let Some(i) = family {
            families_used[i] = true;
            taken.push((name.to_string(), FAMILY_COLOURS[i].1));
        } else if spare < SPARE_COLOURS.len() {
            taken.push((name.to_string(), SPARE_COLOURS[spare]));
            spare += 1;
        }
    }
    taken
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
        assert_eq!(opus.tool, Some(Kind::CLAUDE));
        // GPT-5 Codex was only used by Codex; Haiku only by Claude Code.
        assert_eq!(r.models[1].tool, Some(Kind::CODEX));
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
            agent: None,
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
                entry(Some("<unknown>"), &["<unknown>"], 0.0),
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
    fn the_costliest_model_of_a_family_takes_its_colour_the_next_ones_take_spares_then_grey() {
        let names = [
            "Opus 5.5",
            "Opus 4.1",
            "GPT-5 Codex",
            "Not available",
            "Sonnet 5.5",
            "Haiku 5.5",
            "Mistral Large",
            "Gemini",
        ];
        let colours = colours_for(names.into_iter());
        let of = |n: &str| colours.iter().find(|(m, _)| m == n).map(|(_, c)| *c);
        assert_eq!(of("Opus 5.5"), Some(0xD96500));
        assert_eq!(of("Opus 4.1"), Some(0xC2477F));
        assert_eq!(of("GPT-5 Codex"), Some(0x2F7FE0));
        assert_eq!(of("Not available"), None);
        assert_eq!(of("Sonnet 5.5"), Some(0x1F9D8B));
        assert_eq!(of("Haiku 5.5"), Some(0xA869D6));
        assert_eq!(of("Mistral Large"), Some(0x6B7A1F));
        assert_eq!(of("Gemini"), None, "no spare colour is left");
    }

    #[test]
    fn every_column_of_the_list_fits_the_models_card_of_a_normal_window() {
        assert_eq!(model_columns_for_width(690).len(), 9);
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

    fn dated_entry(
        day: &str,
        id: &str,
        model: &str,
        (input, read): (u64, u64),
        cost: f64,
        unpriced: bool,
    ) -> UsageEntry {
        UsageEntry {
            day: day.parse().unwrap(),
            session_id: id.into(),
            agent: None,
            model: Some(model.into()),
            usage: TokenUsage {
                input_tokens: input,
                output_tokens: 7,
                cache_read_tokens: read,
                estimated_cost_usd: cost,
                unpriced_models: if unpriced { vec![model.into()] } else { vec![] },
                ..Default::default()
            },
        }
    }

    fn history_from(entries: Vec<UsageEntry>) -> UsageHistory {
        let mut h = mockup_usage_history(today(), 14);
        h.sessions.clear();
        h.entries = entries;
        h
    }

    #[test]
    fn a_model_with_priced_and_unpriced_versions_is_a_lower_bound_and_is_not_compared() {
        let h = history_from(vec![
            dated_entry("2026-12-22", "a", "claude-opus-5-5", (10, 0), 3.0, false),
            dated_entry(
                "2026-12-22",
                "b",
                "claude-opus-5-5-20260101",
                (10, 0),
                0.0,
                true,
            ),
            dated_entry("2026-12-14", "a", "claude-opus-5-5", (10, 0), 1.0, false),
        ]);
        let r = ModelReport::new(&h, 7);
        let m = &r.models[0];
        assert_eq!(m.cost, Some(3.0));
        assert!(m.cost_is_lower_bound);
        assert_eq!(m.cost_text().as_deref(), Some("at least $3.00"));
        assert_eq!(m.cost_text_short().as_deref(), Some("$3.00+"));
        assert_eq!(m.previous_cost, Some(1.0));
        assert_eq!(m.comparison_text(), None);
        // The agent that ran only the unpriced version has no cost, not $0.00.
        let b = m.agents.iter().find(|a| a.id == "b").unwrap();
        assert_eq!(b.cost, None);
        assert_eq!(
            m.agents.iter().find(|a| a.id == "a").unwrap().cost,
            Some(3.0)
        );
    }

    #[test]
    fn a_period_before_that_was_partly_unpriced_gives_no_comparison() {
        let h = history_from(vec![
            dated_entry("2026-12-22", "a", "claude-opus-5-5", (10, 0), 3.0, false),
            dated_entry("2026-12-14", "a", "claude-opus-5-5", (10, 0), 1.0, false),
            dated_entry(
                "2026-12-14",
                "b",
                "claude-opus-5-5-20260101",
                (10, 0),
                0.0,
                true,
            ),
        ]);
        let r = ModelReport::new(&h, 7);
        assert_eq!(r.models[0].previous_cost, None);
        assert_eq!(r.previous_cost, None);
        assert_eq!(r.models[0].comparison_text(), None);
    }

    #[test]
    fn tokens_are_input_and_output_in_every_view_and_the_cache_only_in_what_they_were() {
        let h = history_from(vec![dated_entry(
            "2026-12-22",
            "a",
            "claude-opus-5-5",
            (1_000_000, 49_000_000),
            3.0,
            false,
        )]);
        let r = ModelReport::new(&h, 7);
        let u = UsageReport::new(&last_days(&h, 7));
        let m = &r.models[0];
        assert_eq!(m.tokens(), 1_000_007);
        assert_eq!(r.total_tokens, 1_000_007);
        assert_eq!(u.totals.tokens, Some(r.total_tokens));
        assert_eq!(m.days.last().unwrap().tokens, 1_000_007);
        assert_eq!(m.agents[0].tokens, 1_000_007);
        assert_eq!(m.all_tokens(), 50_000_007);
    }

    #[test]
    fn a_model_used_by_agents_that_are_gone_is_not_called_both_tools() {
        let h = history_from(vec![
            dated_entry(
                "2026-12-22",
                "gone-1",
                "claude-opus-5-5",
                (10, 0),
                3.0,
                false,
            ),
            dated_entry(
                "2026-12-22",
                "gone-2",
                "claude-opus-5-5",
                (10, 0),
                1.0,
                false,
            ),
        ]);
        let m = &ModelReport::new(&h, 7).models[0];
        assert_eq!(m.tool, None);
        assert!(!m.used_by_both_tools);
    }
}
