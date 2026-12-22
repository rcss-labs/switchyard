//! The Usage screen's numbers, worked out from `usage.history`: cost and tokens per day, per agent,
//! per tool, per repository and per model, and the table of agents. No GTK and no I/O.
//!
//! A missing figure stays missing: a session with no recorded state changes has no worked time,
//! which is "Not available", never zero.

use crate::viewmodel::{agent_kind_label, format_cost, format_tokens, state_label};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use switchyard_proto::*;

pub const NOT_AVAILABLE: &str = "Not available";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Cost,
    Tokens,
}

impl Metric {
    pub fn name(self) -> &'static str {
        match self {
            Metric::Cost => "cost",
            Metric::Tokens => "tokens",
        }
    }
    pub fn from_name(name: &str) -> Option<Metric> {
        [Metric::Cost, Metric::Tokens]
            .into_iter()
            .find(|m| m.name() == name)
    }
}

/// What "Who took the most" is grouped by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grouping {
    Agent,
    Tool,
    Repository,
    Model,
}

impl Grouping {
    pub const ALL: [Grouping; 4] = [
        Grouping::Agent,
        Grouping::Tool,
        Grouping::Repository,
        Grouping::Model,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Grouping::Agent => "Agent",
            Grouping::Tool => "Tool",
            Grouping::Repository => "Repository",
            Grouping::Model => "Model",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Totals {
    pub cost_usd: f64,
    /// Tokens in and out; cached tokens are not counted twice.
    pub tokens: u64,
}

impl Totals {
    pub fn value(&self, metric: Metric) -> f64 {
        match metric {
            Metric::Cost => self.cost_usd,
            Metric::Tokens => self.tokens as f64,
        }
    }
    fn add(&mut self, usage: &TokenUsage) {
        self.cost_usd += usage.estimated_cost_usd;
        self.tokens += usage.input_tokens + usage.output_tokens;
    }
}

/// One calendar day of the chart: what each tool used.
#[derive(Debug, Clone, PartialEq)]
pub struct DayBar {
    pub day: NaiveDate,
    pub claude: Totals,
    pub codex: Totals,
}

impl DayBar {
    pub fn tool(&self, kind: AgentKind) -> &Totals {
        match kind {
            AgentKind::Claude => &self.claude,
            AgentKind::Codex => &self.codex,
        }
    }
    pub fn value(&self, kind: AgentKind, metric: Metric) -> f64 {
        self.tool(kind).value(metric)
    }
    pub fn total(&self, metric: Metric) -> f64 {
        self.claude.value(metric) + self.codex.value(metric)
    }
}

/// One row of the agents table.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentRow {
    pub id: String,
    pub name: String,
    pub tool: AgentKind,
    pub repository: String,
    /// Models seen in the period; empty when Core did not record any.
    pub models: Vec<String>,
    pub result: String,
    pub totals: Totals,
    pub worked_seconds: Option<u64>,
    pub waited_seconds: Option<u64>,
}

impl AgentRow {
    pub fn model_text(&self) -> String {
        if self.models.is_empty() {
            NOT_AVAILABLE.into()
        } else {
            self.models.join(", ")
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShareRow {
    pub label: String,
    /// Set when every part of the row belongs to one tool, so the bar can take its colour.
    pub tool: Option<AgentKind>,
    pub value: f64,
    /// Share of everything in the period, rounded.
    pub percent: u32,
    /// Length of the bar against the first row, 0 to 1.
    pub relative: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Facts {
    pub agents_finished: usize,
    pub pull_requests: usize,
    pub approvals_answered: u32,
    pub approvals_denied: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageReport {
    pub days: Vec<DayBar>,
    pub totals: Totals,
    pub worked_seconds: Option<u64>,
    pub waited_seconds: Option<u64>,
    pub agents: Vec<AgentRow>,
    pub facts: Facts,
    pub unpriced_models: Vec<String>,
    pub times_since: Option<DateTime<Utc>>,
    has_entries: bool,
    entries: Vec<EntryView>,
}

#[derive(Debug, Clone, PartialEq)]
struct EntryView {
    session_name: String,
    tool: AgentKind,
    repository: String,
    model: String,
    totals: Totals,
}

pub const SCRATCH: &str = "Scratch folder";
pub const MODEL_NOT_RECORDED: &str = "Not recorded";

fn sum_known(values: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    values.fold(None, |sum, v| match (sum, v) {
        (None, v) => v,
        (Some(s), Some(v)) => Some(s + v),
        (s, None) => s,
    })
}

impl UsageReport {
    pub fn new(history: &UsageHistory) -> UsageReport {
        let sessions: BTreeMap<&str, &UsageSession> = history
            .sessions
            .iter()
            .map(|s| (s.id.as_str(), s))
            .collect();

        let mut days: Vec<DayBar> = vec![];
        let mut day = history.from;
        while day <= history.to {
            days.push(DayBar {
                day,
                claude: Totals::default(),
                codex: Totals::default(),
            });
            day += Duration::days(1);
        }

        let mut totals = Totals::default();
        let mut unpriced: Vec<String> = vec![];
        let mut per_session: BTreeMap<&str, (Totals, Vec<String>)> = BTreeMap::new();
        let mut entries = vec![];
        for entry in &history.entries {
            totals.add(&entry.usage);
            unpriced.extend(entry.usage.unpriced_models.iter().cloned());
            let session = sessions.get(entry.session_id.as_str());
            if let (Some(session), Some(bar)) =
                (session, days.iter_mut().find(|bar| bar.day == entry.day))
            {
                match session.agent {
                    AgentKind::Claude => bar.claude.add(&entry.usage),
                    AgentKind::Codex => bar.codex.add(&entry.usage),
                }
            }
            let slot = per_session.entry(entry.session_id.as_str()).or_default();
            slot.0.add(&entry.usage);
            if let Some(model) = &entry.model {
                let label = model_label(model);
                if !slot.1.contains(&label) {
                    slot.1.push(label);
                }
            }
            if let Some(session) = session {
                let mut one = Totals::default();
                one.add(&entry.usage);
                entries.push(EntryView {
                    session_name: session.name.clone(),
                    tool: session.agent,
                    repository: session.repo.clone().unwrap_or_else(|| SCRATCH.to_string()),
                    model: entry
                        .model
                        .as_deref()
                        .map(model_label)
                        .unwrap_or_else(|| MODEL_NOT_RECORDED.to_string()),
                    totals: one,
                });
            }
        }
        unpriced.sort();
        unpriced.dedup();

        let agents: Vec<AgentRow> = history
            .sessions
            .iter()
            .map(|s| {
                let (totals, mut models) =
                    per_session.get(s.id.as_str()).cloned().unwrap_or_default();
                models.sort();
                AgentRow {
                    id: s.id.clone(),
                    name: s.name.clone(),
                    tool: s.agent,
                    repository: s.repo.clone().unwrap_or_else(|| SCRATCH.to_string()),
                    models,
                    result: s
                        .state
                        .map(|st| state_label(st).to_string())
                        .unwrap_or_else(|| "Discarded".into()),
                    totals,
                    worked_seconds: s.worked_seconds,
                    waited_seconds: s.waited_seconds,
                }
            })
            .collect();

        let facts = Facts {
            agents_finished: history
                .sessions
                .iter()
                .filter(|s| s.state == Some(SessionState::Done))
                .count(),
            pull_requests: history.sessions.iter().filter(|s| s.pull_request).count(),
            approvals_answered: history
                .sessions
                .iter()
                .map(|s| s.approvals_allowed + s.approvals_denied)
                .sum(),
            approvals_denied: history.sessions.iter().map(|s| s.approvals_denied).sum(),
        };

        UsageReport {
            days,
            totals,
            worked_seconds: sum_known(history.sessions.iter().map(|s| s.worked_seconds)),
            waited_seconds: sum_known(history.sessions.iter().map(|s| s.waited_seconds)),
            agents,
            facts,
            unpriced_models: unpriced,
            times_since: history.times_since,
            has_entries: !history.entries.is_empty(),
            entries,
        }
    }

    /// Nothing was recorded in the period at all.
    pub fn is_empty(&self) -> bool {
        !self.has_entries && self.agents.is_empty()
    }

    /// "A lower bound" note when some model has no price, so the cost is never read as exact.
    pub fn cost_note(&self) -> Option<String> {
        crate::viewmodel::unpriced_note(&self.unpriced_models)
            .map(|note| format!("at least this much: {note}"))
    }

    /// Everything grouped, biggest first. Rows without any use are left out.
    pub fn shares(&self, grouping: Grouping, metric: Metric) -> Vec<ShareRow> {
        let mut rows: BTreeMap<String, (f64, Option<AgentKind>, bool)> = BTreeMap::new();
        for entry in &self.entries {
            let label = match grouping {
                Grouping::Agent => entry.session_name.clone(),
                Grouping::Tool => agent_kind_label(entry.tool).to_string(),
                Grouping::Repository => entry.repository.clone(),
                Grouping::Model => entry.model.clone(),
            };
            let slot = rows.entry(label).or_insert((0.0, Some(entry.tool), true));
            slot.0 += entry.totals.value(metric);
            if slot.1 != Some(entry.tool) {
                slot.1 = None;
            }
        }
        let all: f64 = rows.values().map(|r| r.0).sum();
        let mut rows: Vec<(String, (f64, Option<AgentKind>, bool))> = rows.into_iter().collect();
        rows.sort_by(|a, b| {
            b.1 .0
                .partial_cmp(&a.1 .0)
                .unwrap_or(Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        let top = rows.first().map(|r| r.1 .0).unwrap_or(0.0);
        rows.into_iter()
            .map(|(label, (value, tool, _))| ShareRow {
                label,
                tool,
                value,
                percent: if all > 0.0 {
                    (value / all * 100.0).round() as u32
                } else {
                    0
                },
                relative: if top > 0.0 { value / top } else { 0.0 },
            })
            .collect()
    }
}

/// "claude-opus-5-5" reads "Opus 5.5" and "gpt-5-codex" reads "GPT-5 Codex"; anything else is shown as Core
/// recorded it.
pub fn model_label(id: &str) -> String {
    let parts: Vec<&str> = id.split('-').collect();
    let capital = |word: &str| {
        let mut chars = word.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => String::new(),
        }
    };
    let numeric = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    match parts.as_slice() {
        ["claude", family, major, minor]
            if numeric(major) && numeric(minor) && minor.len() <= 2 =>
        {
            format!("{} {major}.{minor}", capital(family))
        }
        ["claude", family, major] if numeric(major) => format!("{} {major}", capital(family)),
        ["gpt", version, rest @ ..] if numeric(version) || version.contains('.') => {
            let tail: Vec<String> = rest.iter().map(|w| capital(w)).collect();
            if tail.is_empty() {
                format!("GPT-{version}")
            } else {
                format!("GPT-{version} {}", tail.join(" "))
            }
        }
        _ => id.to_string(),
    }
}

/// "75 h", "16.0 h", "45 min"; None is "Not available", never zero.
pub fn format_hours(seconds: Option<u64>) -> String {
    match seconds {
        None => NOT_AVAILABLE.into(),
        Some(s) if s < 60 => "under a minute".into(),
        Some(s) if s < 3600 => format!("{} min", s / 60),
        Some(s) if s < 100 * 3600 => format!("{:.1} h", s as f64 / 3600.0),
        Some(s) => format!("{} h", (s as f64 / 3600.0).round() as u64),
    }
}

pub fn format_value(metric: Metric, value: f64) -> String {
    match metric {
        Metric::Cost => format_cost(value),
        Metric::Tokens => format_tokens(value.round() as u64),
    }
}

/// A short number for the chart's axis: "$5", "$2.50", "1.5M".
pub fn format_axis(metric: Metric, value: f64) -> String {
    match metric {
        Metric::Cost if value.fract().abs() < 0.005 => format!("${}", value.round() as i64),
        Metric::Cost => format!("${value:.2}"),
        Metric::Tokens => format_tokens(value.round() as u64),
    }
}

/// The chart's top and its grid lines: a round number above the highest bar.
pub fn chart_scale(days: &[DayBar], metric: Metric) -> (f64, Vec<f64>) {
    let highest = days.iter().map(|d| d.total(metric)).fold(0.0, f64::max);
    let top = nice_ceiling(highest);
    (top, vec![0.0, top / 3.0, top * 2.0 / 3.0, top])
}

/// 1, 2, 2.5, 5 or 10 times a power of ten, not below `value`; 1 when there is nothing to show.
pub fn nice_ceiling(value: f64) -> f64 {
    if value <= 0.0 || !value.is_finite() {
        return 1.0;
    }
    let power = 10f64.powf(value.log10().floor());
    for step in [1.0, 2.0, 3.0, 5.0, 10.0] {
        if step * power >= value * 0.999_999 {
            return step * power;
        }
    }
    10.0 * power
}

/// The bar under a pointer at `fraction` (0 to 1) of the chart's width.
pub fn slot_at(count: usize, fraction: f64) -> Option<usize> {
    if count == 0 || !(0.0..=1.0).contains(&fraction) {
        return None;
    }
    Some(((fraction * count as f64) as usize).min(count - 1))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentColumn {
    Agent,
    Tool,
    Repository,
    Model,
    Result,
    Worked,
    Waited,
    Cost,
    Tokens,
}

impl AgentColumn {
    pub fn title(self) -> &'static str {
        match self {
            AgentColumn::Agent => "Agent",
            AgentColumn::Tool => "With",
            AgentColumn::Repository => "Repository",
            AgentColumn::Model => "Model",
            AgentColumn::Result => "Result",
            AgentColumn::Worked => "Worked",
            AgentColumn::Waited => "Waited for me",
            AgentColumn::Cost => "Cost",
            AgentColumn::Tokens => "Tokens",
        }
    }
}

/// Ascending order of two rows by a column. A missing figure sorts below every real one.
pub fn compare_agents(column: AgentColumn, a: &AgentRow, b: &AgentRow) -> Ordering {
    let number = |x: f64, y: f64| x.partial_cmp(&y).unwrap_or(Ordering::Equal);
    match column {
        AgentColumn::Agent => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        AgentColumn::Tool => a.tool.cmp_key().cmp(&b.tool.cmp_key()),
        AgentColumn::Repository => a
            .repository
            .to_lowercase()
            .cmp(&b.repository.to_lowercase()),
        AgentColumn::Model => a.model_text().cmp(&b.model_text()),
        AgentColumn::Result => a.result.cmp(&b.result),
        AgentColumn::Worked => a.worked_seconds.cmp(&b.worked_seconds),
        AgentColumn::Waited => a.waited_seconds.cmp(&b.waited_seconds),
        AgentColumn::Cost => number(a.totals.cost_usd, b.totals.cost_usd),
        AgentColumn::Tokens => a.totals.tokens.cmp(&b.totals.tokens),
    }
}

trait CmpKey {
    fn cmp_key(&self) -> u8;
}

impl CmpKey for AgentKind {
    fn cmp_key(&self) -> u8 {
        match self {
            AgentKind::Claude => 0,
            AgentKind::Codex => 1,
        }
    }
}

/// Table columns that fit `width` pixels, so the table never scrolls sideways: the least important go first.
pub fn columns_for_width(width: i32) -> Vec<AgentColumn> {
    use AgentColumn::*;
    let all = [Agent, Tool, Repository, Model, Result, Worked, Waited, Cost];
    let keep = match width {
        w if w >= 900 => 8,
        w if w >= 760 => 7,
        w if w >= 640 => 6,
        w if w >= 520 => 4,
        _ => 3,
    };
    // Dropped in this order: Repository, Result, Model, Tool, Waited.
    let mut columns = all.to_vec();
    for drop in [Repository, Result, Model, Tool, Waited] {
        if columns.len() <= keep {
            break;
        }
        columns.retain(|c| *c != drop);
    }
    columns
}

/// The period's hover text for a day: "Mon 21 Dec: Claude Code $4.10, Codex $1.00".
pub fn day_summary(bar: &DayBar, metric: Metric) -> String {
    format!(
        "{}: Claude Code {}, Codex {}",
        bar.day.format("%a %-d %b"),
        format_value(metric, bar.claude.value(metric)),
        format_value(metric, bar.codex.value(metric)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sample_usage_history;

    fn report() -> UsageReport {
        UsageReport::new(&sample_usage_history())
    }

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn every_day_of_the_period_has_a_bar_split_by_tool() {
        let r = report();
        assert_eq!(r.days.len(), 30);
        assert_eq!(r.days.first().unwrap().day, day("2026-11-23"));
        assert_eq!(r.days.last().unwrap().day, day("2026-12-22"));
        let today = r.days.last().unwrap();
        assert!(today.claude.cost_usd > 0.0);
        assert!(today.codex.cost_usd > 0.0);
        let by_bars: f64 = r.days.iter().map(|d| d.total(Metric::Cost)).sum();
        assert!((by_bars - r.totals.cost_usd).abs() < 1e-9);
    }

    #[test]
    fn tokens_count_input_and_output_but_not_the_cache() {
        let mut history = sample_usage_history();
        history.entries.truncate(1);
        history.entries[0].usage = TokenUsage {
            input_tokens: 10,
            output_tokens: 5,
            cache_read_tokens: 1000,
            cache_write_tokens: 1000,
            estimated_cost_usd: 0.5,
            unpriced_models: vec![],
        };
        let r = UsageReport::new(&history);
        assert_eq!(r.totals.tokens, 15);
    }

    #[test]
    fn worked_time_adds_what_is_known_and_is_not_available_when_nothing_is() {
        let r = report();
        let known: u64 = sample_usage_history()
            .sessions
            .iter()
            .filter_map(|s| s.worked_seconds)
            .sum();
        assert_eq!(r.worked_seconds, Some(known));
        let mut history = sample_usage_history();
        for s in &mut history.sessions {
            s.worked_seconds = None;
            s.waited_seconds = None;
        }
        let r = UsageReport::new(&history);
        assert_eq!(r.worked_seconds, None);
        assert_eq!(format_hours(r.worked_seconds), "Not available");
        assert_eq!(r.waited_seconds, None);
    }

    #[test]
    fn an_agent_without_recorded_time_shows_not_available_not_zero() {
        let mut history = sample_usage_history();
        history.sessions[0].worked_seconds = None;
        let r = UsageReport::new(&history);
        assert_eq!(r.agents[0].worked_seconds, None);
        assert_eq!(format_hours(r.agents[0].worked_seconds), "Not available");
        assert_eq!(format_hours(Some(0)), "under a minute");
    }

    #[test]
    fn hours_read_plainly() {
        assert_eq!(format_hours(Some(45 * 60)), "45 min");
        assert_eq!(format_hours(Some(16 * 3600)), "16.0 h");
        assert_eq!(format_hours(Some(75 * 3600)), "75.0 h");
        assert_eq!(format_hours(Some(240 * 3600)), "240 h");
    }

    #[test]
    fn who_took_the_most_groups_by_agent_tool_repository_and_model() {
        let r = report();
        let by_agent = r.shares(Grouping::Agent, Metric::Cost);
        assert_eq!(by_agent.len(), r.agents.len());
        assert!(by_agent.windows(2).all(|w| w[0].value >= w[1].value));
        assert_eq!(by_agent[0].relative, 1.0);

        let by_tool = r.shares(Grouping::Tool, Metric::Cost);
        assert_eq!(by_tool.len(), 2);
        let percent: u32 = by_tool.iter().map(|s| s.percent).sum();
        assert!((99..=101).contains(&percent));

        let by_repo = r.shares(Grouping::Repository, Metric::Cost);
        assert!(by_repo.iter().any(|s| s.label == "infra"));
        assert!(by_repo.iter().any(|s| s.label == SCRATCH));

        let by_model = r.shares(Grouping::Model, Metric::Tokens);
        assert!(by_model.iter().any(|s| s.label == "Opus 5.5"));
        assert!(by_model.iter().any(|s| s.label == MODEL_NOT_RECORDED));
    }

    #[test]
    fn a_share_row_takes_a_tool_colour_only_when_all_of_it_is_one_tool() {
        let r = report();
        let by_repo = r.shares(Grouping::Repository, Metric::Cost);
        let infra = by_repo.iter().find(|s| s.label == "infra").unwrap();
        assert_eq!(infra.tool, None);
        let by_agent = r.shares(Grouping::Agent, Metric::Cost);
        assert!(by_agent.iter().all(|s| s.tool.is_some()));
    }

    #[test]
    fn the_facts_count_finished_agents_pull_requests_and_answers() {
        let r = report();
        let history = sample_usage_history();
        assert_eq!(
            r.facts.approvals_denied,
            history
                .sessions
                .iter()
                .map(|s| s.approvals_denied)
                .sum::<u32>()
        );
        assert_eq!(
            r.facts.pull_requests,
            history.sessions.iter().filter(|s| s.pull_request).count()
        );
        assert!(r.facts.agents_finished >= 1);
    }

    #[test]
    fn a_discarded_agent_keeps_its_name_and_says_discarded() {
        let r = report();
        let gone = r.agents.iter().find(|a| a.result == "Discarded").unwrap();
        assert!(!gone.name.is_empty());
    }

    #[test]
    fn unpriced_models_make_the_cost_a_lower_bound() {
        let mut history = sample_usage_history();
        history.entries[0].usage.unpriced_models = vec!["gpt-9-codex".into()];
        let r = UsageReport::new(&history);
        let note = r.cost_note().unwrap();
        assert!(note.contains("gpt-9-codex"), "{note}");
        assert_eq!(report().cost_note(), None);
    }

    #[test]
    fn nothing_recorded_is_empty() {
        let history = UsageHistory {
            from: day("2026-12-16"),
            to: day("2026-12-22"),
            times_since: None,
            entries: vec![],
            sessions: vec![],
        };
        let r = UsageReport::new(&history);
        assert!(r.is_empty());
        assert_eq!(r.days.len(), 7);
        assert!(r.shares(Grouping::Agent, Metric::Cost).is_empty());
    }

    #[test]
    fn model_ids_read_as_names() {
        assert_eq!(model_label("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(model_label("claude-sonnet-5-5"), "Sonnet 5.5");
        assert_eq!(model_label("gpt-5-codex"), "GPT-5 Codex");
        assert_eq!(model_label("something-else"), "something-else");
    }

    #[test]
    fn the_chart_scale_is_a_round_number_above_the_highest_day() {
        assert_eq!(nice_ceiling(14.1), 20.0);
        assert_eq!(nice_ceiling(7.2), 10.0);
        assert_eq!(nice_ceiling(2.4), 3.0);
        assert_eq!(nice_ceiling(0.0), 1.0);
        let r = report();
        let (top, ticks) = chart_scale(&r.days, Metric::Cost);
        let highest = r
            .days
            .iter()
            .map(|d| d.total(Metric::Cost))
            .fold(0.0, f64::max);
        assert!(top >= highest);
        assert_eq!(ticks.first(), Some(&0.0));
        assert_eq!(ticks.last(), Some(&top));
    }

    #[test]
    fn a_pointer_over_the_chart_finds_its_day() {
        assert_eq!(slot_at(30, 0.0), Some(0));
        assert_eq!(slot_at(30, 0.5), Some(15));
        assert_eq!(slot_at(30, 1.0), Some(29));
        assert_eq!(slot_at(30, -0.1), None);
        assert_eq!(slot_at(0, 0.5), None);
    }

    #[test]
    fn sorting_puts_a_missing_figure_below_every_real_one() {
        let mut rows = report().agents;
        rows[0].worked_seconds = None;
        rows.sort_by(|a, b| compare_agents(AgentColumn::Worked, b, a));
        assert_eq!(rows.last().unwrap().worked_seconds, None);
        rows.sort_by(|a, b| compare_agents(AgentColumn::Cost, b, a));
        assert!(rows[0].totals.cost_usd >= rows[1].totals.cost_usd);
        rows.sort_by(|a, b| compare_agents(AgentColumn::Agent, a, b));
        assert!(rows[0].name.to_lowercase() <= rows[1].name.to_lowercase());
    }

    #[test]
    fn narrow_tables_drop_columns_and_keep_the_agent_and_cost() {
        let wide = columns_for_width(1200);
        assert_eq!(wide.len(), 8);
        let narrow = columns_for_width(400);
        assert!(narrow.contains(&AgentColumn::Agent) && narrow.contains(&AgentColumn::Cost));
        assert!(narrow.len() < wide.len());
        for width in [400, 560, 700, 800, 1000] {
            let c = columns_for_width(width);
            assert!(c.len() >= columns_for_width(width - 50).len());
        }
    }

    #[test]
    fn a_day_reads_in_words_for_the_hover_and_the_screen_reader() {
        let r = report();
        let text = day_summary(r.days.last().unwrap(), Metric::Cost);
        assert!(text.contains("Dec") && text.contains("Claude Code $") && text.contains("Codex $"));
    }
}
