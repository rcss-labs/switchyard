//! Token usage from the agents' own session logs.
//!
//! Claude Code transcripts (`~/.claude/projects/**/*.jsonl`): `assistant`
//! lines carry `message.id`, `requestId`, `message.model` and `message.usage`
//! (`input_tokens`, `output_tokens`, `cache_read_input_tokens`,
//! `cache_creation_input_tokens`, a `cache_creation` object splitting writes
//! into `ephemeral_5m_input_tokens` and `ephemeral_1h_input_tokens`, and
//! `speed`). One API response can be logged several times while streaming, so
//! the last line per (message id, request id) wins.
//!
//! Codex sessions (`~/.codex/sessions/**/*.jsonl`): `event_msg` lines with
//! `payload.type == "token_count"` carry cumulative
//! `payload.info.total_token_usage` and the last request's
//! `payload.info.last_token_usage`; `turn_context` lines carry the model.
//! Codex `input_tokens` includes cached tokens, which are split out here.
//! Each increase of the cumulative total is priced at the model of the most
//! recent `turn_context` before it.
//!
//! Cost is estimated only for models in the `PriceTable`. Tokens from a model
//! that is not in the table are counted, cost nothing, and the model name is
//! listed in `UsageReport::unpriced_models` so callers can tell "unknown"
//! from "free".

use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use switchyard_proto::model::TokenUsage;

/// Where `PriceTable::builtin` comes from. Update both when prices change.
pub const PRICES_SOURCES: &[&str] = &[
    "https://platform.claude.com/docs/en/about-claude/pricing",
    "https://developers.openai.com/api/docs/pricing",
];
/// Date the built-in table was last checked against `PRICES_SOURCES`.
pub const PRICES_CHECKED: &str = "2026-12-22";

/// Usage plus the models whose tokens could not be priced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageReport {
    pub usage: TokenUsage,
    /// Sorted, deduplicated. `<unknown>` means the log named no model.
    pub unpriced_models: Vec<String>,
    /// The same figures by model; `usage` is exactly their sum. `<unknown>` is the key for
    /// requests whose log named no model. Each entry lists its own unpriced labels.
    pub models: BTreeMap<String, TokenUsage>,
}

impl UsageReport {
    pub fn merge(&mut self, other: &UsageReport) {
        add_usage(&mut self.usage, &other.usage);
        let set: BTreeSet<String> = self
            .unpriced_models
            .iter()
            .chain(&other.unpriced_models)
            .cloned()
            .collect();
        self.unpriced_models = set.into_iter().collect();
        for (model, usage) in &other.models {
            let mine = self.models.entry(model.clone()).or_default();
            add_usage(mine, usage);
            let names: BTreeSet<String> = mine
                .unpriced_models
                .iter()
                .chain(&usage.unpriced_models)
                .cloned()
                .collect();
            mine.unpriced_models = names.into_iter().collect();
        }
    }
}

/// The model name used for requests whose log named none.
pub const UNKNOWN_MODEL: &str = "<unknown>";

/// USD per million tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rates {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write_5m: f64,
    pub cache_write_1h: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelPrice {
    pub rates: Rates,
    /// Requests whose prompt exceeds the threshold are billed at these rates.
    pub long_context: Option<(u64, Rates)>,
    /// Fast-mode (input, output) USD per million tokens. Cache rates scale by
    /// the same factor as input. When absent, fast-mode turns are unpriced.
    pub fast: Option<(f64, f64)>,
}

#[derive(Debug, Clone)]
pub struct PriceTable {
    /// (model id, price). A log model matches an id exactly, or the id plus
    /// `-YYYYMMDD` or `-latest`; anything else (a newer minor version, say)
    /// is unpriced rather than guessed.
    entries: Vec<(String, ModelPrice)>,
}

impl PriceTable {
    pub fn new(entries: Vec<(String, ModelPrice)>) -> Self {
        Self { entries }
    }

    /// Prices from `PRICES_SOURCES` as of `PRICES_CHECKED`. Standard
    /// (non-batch, global-routing) rates.
    pub fn builtin() -> Self {
        builtin_entries()
    }

    pub fn lookup(&self, model: &str) -> Option<ModelPrice> {
        self.entries
            .iter()
            .find(|(id, _)| {
                model == id
                    || model.strip_prefix(id.as_str()).is_some_and(|rest| {
                        rest == "-latest"
                            || rest.strip_prefix('-').is_some_and(|d| {
                                d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit())
                            })
                    })
            })
            .map(|(_, price)| *price)
    }
}

/// Claude rates from the published per-MTok columns.
fn claude(input: f64, w5: f64, w1: f64, read: f64, output: f64) -> Rates {
    Rates {
        input,
        output,
        cache_read: read,
        cache_write_5m: w5,
        cache_write_1h: w1,
    }
}

/// OpenAI publishes one cached-input rate. Cache writes (rare in Codex logs)
/// are billed at the input rate.
fn openai(input: f64, cached: f64, output: f64) -> Rates {
    Rates {
        input,
        output,
        cache_read: cached,
        cache_write_5m: input,
        cache_write_1h: input,
    }
}

fn simple(rates: Rates) -> ModelPrice {
    ModelPrice {
        rates,
        long_context: None,
        fast: None,
    }
}

fn builtin_entries() -> PriceTable {
    let mut e: Vec<(String, ModelPrice)> = Vec::new();
    let mut add = |ids: &[&str], price: ModelPrice| {
        for id in ids {
            e.push(((*id).to_string(), price));
        }
    };
    // Claude Fable / Mythos
    let fast_fable_52 = Some((16.0, 80.0));
    add(
        &["claude-fable-5-2", "claude-mythos-5-2"],
        ModelPrice {
            fast: fast_fable_52,
            ..simple(claude(8.0, 10.0, 16.0, 0.2, 40.0))
        },
    );
    add(
        &["claude-fable-5-1", "claude-mythos-5-1"],
        simple(claude(10.0, 12.5, 20.0, 0.25, 50.0)),
    );
    add(
        &["claude-fable-5", "claude-mythos-5"],
        simple(claude(10.0, 12.5, 20.0, 1.0, 50.0)),
    );
    // Claude Opus
    add(
        &["claude-opus-5-6", "claude-opus-5-5"],
        ModelPrice {
            fast: Some((8.0, 40.0)),
            ..simple(claude(4.0, 5.0, 8.0, 0.2, 20.0))
        },
    );
    add(
        &["claude-opus-5"],
        ModelPrice {
            fast: Some((10.0, 50.0)),
            ..simple(claude(5.0, 6.25, 10.0, 0.5, 25.0))
        },
    );
    add(
        &[
            "claude-opus-4-8",
            "claude-opus-4-7",
            "claude-opus-4-6",
            "claude-opus-4-5",
        ],
        simple(claude(5.0, 6.25, 10.0, 0.5, 25.0)),
    );
    add(
        &["claude-opus-4-1", "claude-opus-4-0", "claude-opus-4"],
        simple(claude(15.0, 18.75, 30.0, 1.5, 75.0)),
    );
    // Claude Sonnet
    add(
        &["claude-sonnet-5-6", "claude-sonnet-5-5"],
        simple(claude(2.0, 2.5, 4.0, 0.1, 10.0)),
    );
    add(
        &["claude-sonnet-5"],
        simple(claude(2.0, 2.5, 4.0, 0.2, 10.0)),
    );
    add(
        &[
            "claude-sonnet-4-6",
            "claude-sonnet-4-5",
            "claude-sonnet-4-0",
            "claude-sonnet-4",
        ],
        simple(claude(3.0, 3.75, 6.0, 0.3, 15.0)),
    );
    // Claude Haiku
    add(
        &["claude-haiku-5-5"],
        ModelPrice {
            rates: claude(0.1, 0.125, 0.2, 0.01, 0.5),
            long_context: Some((100_000, claude(0.5, 0.625, 1.0, 0.05, 2.5))),
            fast: None,
        },
    );
    add(
        &["claude-haiku-4-5"],
        simple(claude(1.0, 1.25, 2.0, 0.1, 5.0)),
    );
    // OpenAI (Codex). Requests over 272K input tokens use the long rates.
    let long = |short: Rates, long: Rates| ModelPrice {
        rates: short,
        long_context: Some((272_000, long)),
        fast: None,
    };
    add(
        &["gpt-6.3-astra", "gpt-6.2-astra"],
        long(openai(8.0, 0.4, 40.0), openai(16.0, 0.8, 60.0)),
    );
    add(
        &["gpt-6.2-sol", "gpt-6.1-sol"],
        long(openai(2.0, 0.1, 10.0), openai(4.0, 0.2, 15.0)),
    );
    add(
        &["gpt-6.1-terra"],
        long(openai(1.0, 0.05, 5.0), openai(2.0, 0.1, 7.5)),
    );
    add(
        &["gpt-6-astra"],
        long(openai(10.0, 1.0, 50.0), openai(20.0, 2.0, 75.0)),
    );
    add(
        &["gpt-6-sol"],
        long(openai(2.0, 0.2, 10.0), openai(4.0, 0.4, 15.0)),
    );
    add(
        &["gpt-6-luna"],
        long(openai(0.1, 0.01, 0.5), openai(0.2, 0.02, 0.75)),
    );
    add(
        &["gpt-5.6-sol"],
        long(openai(5.0, 0.5, 30.0), openai(10.0, 1.0, 45.0)),
    );
    add(
        &["gpt-5.6-terra"],
        long(openai(2.0, 0.2, 12.0), openai(4.0, 0.4, 18.0)),
    );
    add(
        &["gpt-5.6-luna"],
        long(openai(0.2, 0.02, 1.2), openai(0.4, 0.04, 1.8)),
    );
    add(
        &["gpt-5.5"],
        long(openai(5.0, 0.5, 30.0), openai(10.0, 1.0, 45.0)),
    );
    add(
        &["gpt-5.4"],
        long(openai(2.5, 0.25, 15.0), openai(5.0, 0.5, 22.5)),
    );
    add(&["gpt-5.4-mini"], simple(openai(0.75, 0.075, 4.5)));
    add(&["gpt-5.4-nano"], simple(openai(0.2, 0.02, 1.25)));
    add(
        &["gpt-5.3-codex", "gpt-5.2"],
        simple(openai(1.75, 0.175, 14.0)),
    );
    add(&["gpt-5.1"], simple(openai(1.25, 0.125, 10.0)));
    PriceTable::new(e)
}

/// One request's token counts, split by price category.
#[derive(Debug, Clone, Default)]
struct Turn {
    model: Option<String>,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write_5m: u64,
    cache_write_1h: u64,
    fast: bool,
    /// Codex: prompt size as reported for this request, for the long-context tier.
    prompt_tokens: Option<u64>,
}

impl Turn {
    fn is_empty(&self) -> bool {
        self.input + self.output + self.cache_read + self.cache_write_5m + self.cache_write_1h == 0
    }

    fn add_to(&self, total: &mut TokenUsage) {
        total.input_tokens += self.input;
        total.output_tokens += self.output;
        total.cache_read_tokens += self.cache_read;
        total.cache_write_tokens += self.cache_write_5m + self.cache_write_1h;
    }

    /// `None` when the model has no usable price for this turn.
    fn cost(&self, prices: &PriceTable) -> Option<f64> {
        let price = prices.lookup(self.model.as_deref()?)?;
        let prompt = self
            .prompt_tokens
            .unwrap_or(self.input + self.cache_read + self.cache_write_5m + self.cache_write_1h);
        let mut rates = match price.long_context {
            Some((threshold, long)) if prompt > threshold => long,
            _ => price.rates,
        };
        if self.fast {
            let (fast_input, fast_output) = price.fast?;
            let factor = fast_input / rates.input;
            rates = Rates {
                input: fast_input,
                output: fast_output,
                cache_read: rates.cache_read * factor,
                cache_write_5m: rates.cache_write_5m * factor,
                cache_write_1h: rates.cache_write_1h * factor,
            };
        }
        Some(
            (self.input as f64 * rates.input
                + self.output as f64 * rates.output
                + self.cache_read as f64 * rates.cache_read
                + self.cache_write_5m as f64 * rates.cache_write_5m
                + self.cache_write_1h as f64 * rates.cache_write_1h)
                / 1_000_000.0,
        )
    }
}

fn total_turns(turns: impl IntoIterator<Item = Turn>, prices: &PriceTable) -> UsageReport {
    let mut models: BTreeMap<String, TokenUsage> = BTreeMap::new();
    let mut unpriced: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for turn in turns {
        if turn.is_empty() {
            continue;
        }
        let key = turn
            .model
            .clone()
            .unwrap_or_else(|| UNKNOWN_MODEL.to_string());
        turn.add_to(models.entry(key.clone()).or_default());
        match turn.cost(prices) {
            Some(cost) => models.entry(key).or_default().estimated_cost_usd += cost,
            None => {
                let name = match (&turn.model, turn.fast) {
                    (Some(model), true) => format!("{model} (fast mode)"),
                    (Some(model), false) => model.clone(),
                    (None, _) => UNKNOWN_MODEL.to_string(),
                };
                unpriced.entry(key).or_default().insert(name);
            }
        }
    }
    let mut report = UsageReport::default();
    let mut all_unpriced = BTreeSet::new();
    for (model, usage) in &mut models {
        let names = unpriced.remove(model).unwrap_or_default();
        usage.unpriced_models = names.iter().cloned().collect();
        all_unpriced.extend(names);
        add_usage(&mut report.usage, usage);
    }
    report.unpriced_models = all_unpriced.into_iter().collect();
    report.models = models;
    report
}

fn field(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

fn timestamp(line: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(line["timestamp"].as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// How instants are cut into calendar days. Core uses the computer's local zone; tests inject
/// their own.
pub trait DayZone: Send + Sync {
    fn day_of(&self, at: DateTime<Utc>) -> NaiveDate;
    /// The instant a calendar day begins (its first midnight if the clocks repeat).
    fn midnight(&self, day: NaiveDate) -> DateTime<Utc>;
    /// Changes when the zone's rules change (the computer was moved to another zone).
    fn id(&self) -> String;
}

/// The computer's local time zone, converted per instant, so daylight saving is respected.
pub struct LocalZone;

impl DayZone for LocalZone {
    fn day_of(&self, at: DateTime<Utc>) -> NaiveDate {
        at.with_timezone(&chrono::Local).date_naive()
    }
    fn midnight(&self, day: NaiveDate) -> DateTime<Utc> {
        let start = day.and_hms_opt(0, 0, 0).expect("midnight exists");
        chrono::Local
            .from_local_datetime(&start)
            .earliest()
            // The clocks skip midnight: the day begins at the first moment that exists.
            .or_else(|| {
                chrono::Local
                    .from_local_datetime(&(start + Duration::hours(1)))
                    .earliest()
            })
            .map_or_else(|| start.and_utc(), |t| t.with_timezone(&Utc))
    }
    fn id(&self) -> String {
        let link = std::fs::read_link("/etc/localtime")
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        format!("{}|{link}", std::env::var("TZ").unwrap_or_default())
    }
}

/// The calendar of another computer, as the instants its days begin. A log is read where it lies,
/// but its days are the owner's; a time zone by name would need the same rules on both computers.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DayTable(Vec<(NaiveDate, DateTime<Utc>)>);

impl DayTable {
    /// The days from `first` to `last` in `zone`.
    pub fn of(zone: &dyn DayZone, first: NaiveDate, last: NaiveDate) -> Self {
        let days = first.iter_days().take_while(|day| *day <= last);
        Self(days.map(|day| (day, zone.midnight(day))).collect())
    }
}

/// What lies before or after the table counts for its first or last day.
impl DayZone for DayTable {
    fn day_of(&self, at: DateTime<Utc>) -> NaiveDate {
        let next = self.0.partition_point(|(_, begins)| *begins <= at);
        let day = self.0.get(next.saturating_sub(1));
        day.map_or_else(|| at.date_naive(), |(day, _)| *day)
    }
    fn midnight(&self, day: NaiveDate) -> DateTime<Utc> {
        let known = self.0.iter().find(|(d, _)| *d == day);
        let utc = || day.and_hms_opt(0, 0, 0).expect("midnight exists").and_utc();
        known.map_or_else(utc, |(_, begins)| *begins)
    }
    fn id(&self) -> String {
        "table".into()
    }
}

/// A zone given as its offset from UTC at each instant. For tests, and for fixed offsets.
pub struct OffsetZone {
    id: String,
    offset_seconds: Box<dyn Fn(DateTime<Utc>) -> i32 + Send + Sync>,
}

impl OffsetZone {
    pub fn new(
        id: impl Into<String>,
        offset_seconds: impl Fn(DateTime<Utc>) -> i32 + Send + Sync + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            offset_seconds: Box::new(offset_seconds),
        }
    }

    pub fn fixed(offset_seconds: i32) -> Self {
        Self::new(format!("fixed{offset_seconds}"), move |_| offset_seconds)
    }
}

impl DayZone for OffsetZone {
    fn day_of(&self, at: DateTime<Utc>) -> NaiveDate {
        (at + Duration::seconds(i64::from((self.offset_seconds)(at)))).date_naive()
    }
    fn midnight(&self, day: NaiveDate) -> DateTime<Utc> {
        let local = day.and_hms_opt(0, 0, 0).expect("midnight exists").and_utc();
        let first = local - Duration::seconds(i64::from((self.offset_seconds)(local)));
        let second = first
            - Duration::seconds(
                i64::from((self.offset_seconds)(first)) - i64::from((self.offset_seconds)(local)),
            );
        [first, second]
            .into_iter()
            .filter(|c| self.day_of(*c) == day && self.day_of(*c - Duration::seconds(1)) != day)
            .min()
            .unwrap_or(second)
    }
    fn id(&self) -> String {
        self.id.clone()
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
) -> UsageReport {
    let mut days = claude_by(text, &utc_bucket(day), prices);
    days.remove(&day.unwrap_or_default()).unwrap_or_default()
}

/// Reads a whole Claude transcript once and returns each day, cut in `zone`, with the same
/// dedup and pricing as `parse_claude_transcript`. A response logged several times counts once,
/// on the day of its last line.
pub fn parse_claude_days(
    text: &str,
    zone: &dyn DayZone,
    prices: &PriceTable,
) -> BTreeMap<NaiveDate, UsageReport> {
    claude_by(text, &zone_bucket(zone), prices)
}

type Bucket<'a> = dyn Fn(&Value) -> Option<NaiveDate> + 'a;

/// One bucket for a whole log (`day` None), or only lines stamped on that UTC day.
fn utc_bucket(day: Option<NaiveDate>) -> impl Fn(&Value) -> Option<NaiveDate> {
    move |line| match day {
        None => Some(NaiveDate::default()),
        // Every line keeps its own day; the caller picks the one it wants after the dedup.
        Some(_) => timestamp(line).map(|t| t.date_naive()),
    }
}

fn zone_bucket(zone: &dyn DayZone) -> impl Fn(&Value) -> Option<NaiveDate> + '_ {
    move |line| timestamp(line).map(|t| zone.day_of(t))
}

fn claude_by(
    text: &str,
    bucket: &Bucket<'_>,
    prices: &PriceTable,
) -> BTreeMap<NaiveDate, UsageReport> {
    // One entry per response id: the day and turn of its last line.
    let mut responses: HashMap<String, (NaiveDate, Turn)> = HashMap::new();
    let mut order = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let Ok(line) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        if line["type"].as_str() != Some("assistant") {
            continue;
        }
        let Some(day) = bucket(&line) else {
            continue;
        };
        let usage = &line["message"]["usage"];
        if !usage.is_object() {
            continue;
        }
        let key = match (line["message"]["id"].as_str(), line["requestId"].as_str()) {
            (Some(id), request) => format!("{id}/{}", request.unwrap_or("")),
            // No id: count each line on its own.
            (None, _) => format!("line-{index}"),
        };
        let total_writes = field(usage, "cache_creation_input_tokens");
        let split = &usage["cache_creation"];
        let (w5, w1) = if split.is_object() {
            (
                field(split, "ephemeral_5m_input_tokens"),
                field(split, "ephemeral_1h_input_tokens"),
            )
        } else {
            (total_writes, 0)
        };
        let turn = Turn {
            model: line["message"]["model"].as_str().map(str::to_string),
            input: field(usage, "input_tokens"),
            output: field(usage, "output_tokens"),
            cache_read: field(usage, "cache_read_input_tokens"),
            cache_write_5m: w5,
            cache_write_1h: w1,
            fast: usage["speed"].as_str() == Some("fast"),
            prompt_tokens: None,
        };
        if responses.insert(key.clone(), (day, turn)).is_none() {
            order.push(key);
        }
    }
    let mut by_day: BTreeMap<NaiveDate, Vec<Turn>> = BTreeMap::new();
    for key in order {
        if let Some((day, turn)) = responses.remove(&key) {
            by_day.entry(day).or_default().push(turn);
        }
    }
    by_day
        .into_iter()
        .map(|(day, turns)| (day, total_turns(turns, prices)))
        .collect()
}

#[derive(Clone, Default)]
struct CodexTotals {
    input: u64,
    cached: u64,
    output: u64,
    cache_write: u64,
}

impl CodexTotals {
    fn from(info: &Value) -> Self {
        let cached = field(info, "cached_input_tokens");
        Self {
            input: field(info, "input_tokens").saturating_sub(cached),
            cached,
            output: field(info, "output_tokens"),
            cache_write: field(info, "cache_write_input_tokens"),
        }
    }

    /// The total before the last turn of `info`.
    fn before_last(&self, info: &Value) -> Self {
        let last = Self::from(&info["last_token_usage"]);
        Self {
            input: self.input.saturating_sub(last.input),
            cached: self.cached.saturating_sub(last.cached),
            output: self.output.saturating_sub(last.output),
            cache_write: self.cache_write.saturating_sub(last.cache_write),
        }
    }

    fn since(&self, earlier: &Self) -> Turn {
        Turn {
            input: self.input.saturating_sub(earlier.input),
            output: self.output.saturating_sub(earlier.output),
            cache_read: self.cached.saturating_sub(earlier.cached),
            cache_write_5m: self.cache_write.saturating_sub(earlier.cache_write),
            ..Turn::default()
        }
    }
}

/// What a forked log says of where it left its parent.
struct CodexFork {
    parent: String,
    end_ordinal: Option<u64>,
    /// It has no history base: what came before is copied into it.
    copied: bool,
}

fn session_meta(log: &str) -> Option<Value> {
    let mut line: Value = serde_json::from_str(log.lines().next()?).ok()?;
    (line["type"] == "session_meta").then(|| line["payload"].take())
}

fn codex_fork(log: &str) -> Option<CodexFork> {
    let meta = session_meta(log)?;
    let base = &meta["history_base"];
    let copied = base.is_null();
    let parent = if copied {
        &meta["forked_from_id"]
    } else {
        &base["thread_id"]
    };
    Some(CodexFork {
        parent: parent.as_str()?.to_string(),
        end_ordinal: base["end_ordinal_exclusive"].as_u64(),
        copied,
    })
}

fn log_of<'a, T: AsRef<str>>(conversations: &'a [T], id: &str) -> Option<&'a str> {
    conversations
        .iter()
        .map(AsRef::as_ref)
        .find(|log| session_meta(log).is_some_and(|meta| meta["id"] == id))
}

/// The lines of a log but its `session_meta` ones.
fn turn_lines(log: &str) -> impl Iterator<Item = Value> + '_ {
    log.lines()
        .filter_map(|raw| serde_json::from_str::<Value>(raw).ok())
        .filter(|line| line["type"] != "session_meta")
}

/// Whether a line of a copy is this line of the parent. Codex writes a copy anew: times, ordinals,
/// the thread's id and fields it has gained since are not compared.
fn alike(copy: &Value, original: &Value) -> bool {
    let (a, b) = (&copy["payload"], &original["payload"]);
    copy["type"] == original["type"]
        && [
            "type",
            "turn_id",
            "message",
            "call_id",
            "arguments",
            "input",
            "output",
            "content",
        ]
        .iter()
        .all(|key| a[*key] == b[*key])
        && a["item"]["content"] == b["item"]["content"]
        && a["info"]["total_token_usage"] == b["info"]["total_token_usage"]
}

/// How many lines two logs begin with alike.
fn common_lines(fork: &str, parent: &str) -> usize {
    turn_lines(fork)
        .zip(turn_lines(parent))
        .take_while(|(a, b)| alike(a, b))
        .count()
}

/// The parent's total at the fork point, when its log says it.
fn total_at_fork(parent: &str, fork: &CodexFork) -> Option<CodexTotals> {
    let end = fork.end_ordinal?;
    let mut figures = parent.lines().rev().filter_map(|raw| {
        let line: Value = serde_json::from_str(raw).ok()?;
        let before = line["ordinal"].as_u64()? < end;
        let info = &line["payload"]["info"]["total_token_usage"];
        (before && line["payload"]["type"] == "token_count" && info.is_object())
            .then(|| CodexTotals::from(info))
    });
    figures.next()
}

/// Reads a Codex session log. Counters are cumulative, so each event is
/// priced on its increase over the previous total, at the model of the latest
/// `turn_context`. With `day`, only increases from events on that UTC day count.
pub fn parse_codex_session(text: &str, day: Option<NaiveDate>, prices: &PriceTable) -> UsageReport {
    let mut days = codex_by(&[text], &utc_bucket(day), prices);
    days.remove(&day.unwrap_or_default()).unwrap_or_default()
}

/// Reads a whole Codex log once and returns each day, cut in `zone`.
pub fn parse_codex_days(
    text: &str,
    zone: &dyn DayZone,
    prices: &PriceTable,
) -> BTreeMap<NaiveDate, UsageReport> {
    codex_by(&[text], &zone_bucket(zone), prices)
}

/// The same for several conversations, each given as its whole log: every one counts from zero,
/// a fork from where it left its parent.
pub fn parse_codex_conversations<T: AsRef<str>>(
    conversations: &[T],
    zone: &dyn DayZone,
    prices: &PriceTable,
) -> BTreeMap<NaiveDate, UsageReport> {
    codex_by(conversations, &zone_bucket(zone), prices)
}

fn codex_by<T: AsRef<str>>(
    conversations: &[T],
    bucket: &Bucket<'_>,
    prices: &PriceTable,
) -> BTreeMap<NaiveDate, UsageReport> {
    let mut by_day: BTreeMap<NaiveDate, Vec<Turn>> = BTreeMap::new();
    for text in conversations {
        let mut model: Option<String> = None;
        let fork = codex_fork(text.as_ref());
        let parent = fork
            .as_ref()
            .and_then(|fork| log_of(conversations, &fork.parent));
        // Of a fork that holds a copy of its parent: how many lines are the parent's.
        let copied = match (&fork, parent) {
            (Some(fork), Some(parent)) if fork.copied => common_lines(text.as_ref(), parent),
            _ => 0,
        };
        let mut previous = fork
            .as_ref()
            .zip(parent)
            .and_then(|(fork, parent)| total_at_fork(parent, fork));
        // Whether a turn of the log's own has begun.
        let mut begun = false;
        for (place, line) in turn_lines(text.as_ref()).enumerate() {
            begun = begun || line["payload"]["type"] == "task_started";
            match line["type"].as_str() {
                Some("turn_context") => {
                    begun = true;
                    if let Some(name) = line["payload"]["model"].as_str() {
                        model = Some(name.to_string());
                    }
                }
                Some("event_msg") if line["payload"]["type"].as_str() == Some("token_count") => {
                    let info = &line["payload"]["info"]["total_token_usage"];
                    if !info.is_object() {
                        continue;
                    }
                    let totals = CodexTotals::from(info);
                    // The parent's: copied, or said again before the fork's first turn.
                    let repeats = !begun && fork.as_ref().is_some_and(|fork| !fork.copied);
                    if place < copied || repeats {
                        previous = Some(totals);
                        continue;
                    }
                    // A fork's totals carry on from its parent's: without the parent's
                    // figure, only the fork's own first turn is new.
                    let before = previous.take().unwrap_or_else(|| match fork {
                        Some(_) => totals.before_last(&line["payload"]["info"]),
                        None => CodexTotals::default(),
                    });
                    let mut turn = totals.since(&before);
                    previous = Some(totals);
                    let Some(day) = bucket(&line) else {
                        continue;
                    };
                    turn.model = model.clone();
                    turn.prompt_tokens =
                        line["payload"]["info"]["last_token_usage"]["input_tokens"].as_u64();
                    by_day.entry(day).or_default().push(turn);
                }
                _ => {}
            }
        }
    }
    by_day
        .into_iter()
        .map(|(day, turns)| (day, total_turns(turns, prices)))
        .collect()
}

// ---------------------------------------------------------------- the plan's limits

/// One window of the plan's limits, as Codex logs it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CodexWindow {
    /// Which window it is; its place in the log does not say.
    pub minutes: u32,
    pub used_percent: f64,
    pub resets_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CodexLimits {
    pub windows: Vec<CodexWindow>,
    pub plan: Option<String>,
    /// There are bought credits left.
    pub credits: Option<bool>,
    pub as_of: DateTime<Utc>,
}

fn event_of(raw: &str, kind: &str) -> Option<(Value, DateTime<Utc>)> {
    // Most lines are not one of these; they are not parsed.
    if !raw.contains(kind) {
        return None;
    }
    let mut line: Value = serde_json::from_str(raw).ok()?;
    if line["type"] != "event_msg" || line["payload"]["type"] != kind {
        return None;
    }
    let at = line["timestamp"].as_str()?.parse().ok()?;
    Some((line["payload"].take(), at))
}

/// The newest figures of the plan's limits in a log, or in the end of one.
pub fn codex_rate_limits(text: &str) -> Option<CodexLimits> {
    text.lines().rev().find_map(|raw| {
        let (payload, at) = event_of(raw, "token_count")?;
        let limits = &payload["rate_limits"];
        let window = |w: &Value| {
            let resets_at = w["resets_at"]
                .as_i64()
                .and_then(|s| DateTime::from_timestamp(s, 0))
                // Versions before 0.50.
                .or_else(|| {
                    let left = w["resets_in_seconds"].as_i64()?;
                    at.checked_add_signed(chrono::TimeDelta::try_seconds(left)?)
                });
            Some(CodexWindow {
                minutes: w["window_minutes"].as_u64().unwrap_or(0).try_into().ok()?,
                used_percent: w["used_percent"].as_f64()?,
                resets_at,
            })
        };
        let windows: Vec<CodexWindow> = [&limits["primary"], &limits["secondary"]]
            .into_iter()
            .filter_map(window)
            .collect();
        // At a reached limit both are null: the figures from before still say it.
        (!windows.is_empty()).then(|| CodexLimits {
            windows,
            plan: limits["plan_type"].as_str().map(str::to_string),
            credits: limits["credits"]["has_credits"]
                .as_bool()
                .map(|has| has || limits["credits"]["unlimited"] == true),
            as_of: at,
        })
    })
}

/// When the last turn of a log ended because of a limit of the plan, if it did.
pub fn codex_stopped_for_limit(text: &str) -> Option<DateTime<Utc>> {
    let last = text
        .lines()
        .rev()
        .find_map(|raw| event_of(raw, "task_complete").or_else(|| event_of(raw, "task_started")));
    let (payload, at) = last?;
    (payload["error"]["codex_error_info"] == "usage_limit_exceeded").then_some(at)
}

pub fn parse_claude_file(
    path: &Path,
    day: Option<NaiveDate>,
    prices: &PriceTable,
) -> std::io::Result<UsageReport> {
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
) -> std::io::Result<UsageReport> {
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

    fn assistant(id: &str, model: &str, ts: &str, input: u64, output: u64) -> String {
        assistant_with(
            id,
            model,
            ts,
            json!({
            "input_tokens": input, "output_tokens": output,
            "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 200}),
        )
    }

    fn assistant_with(id: &str, model: &str, ts: &str, usage: Value) -> String {
        json!({"type": "assistant", "timestamp": ts, "requestId": format!("r-{id}"),
            "message": {"id": id, "model": model, "usage": usage}})
        .to_string()
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn claude_streaming_duplicates_count_once_using_last_line() {
        let text = [
            assistant("m1", "claude-sonnet-4-5", "2026-03-04T10:00:00Z", 100, 5),
            assistant("m1", "claude-sonnet-4-5", "2026-03-04T10:00:01Z", 100, 50),
            assistant("m2", "claude-sonnet-4-5", "2026-03-04T10:00:02Z", 10, 20),
            "not json".to_string(),
            json!({"type": "user", "message": {"usage": {"input_tokens": 999}}}).to_string(),
        ]
        .join("\n");
        let report = parse_claude_transcript(&text, None, &PriceTable::builtin());
        let usage = report.usage;
        assert_eq!(usage.input_tokens, 110);
        assert_eq!(usage.output_tokens, 70);
        assert_eq!(usage.cache_read_tokens, 2000);
        assert_eq!(usage.cache_write_tokens, 400);
        close(
            usage.estimated_cost_usd,
            (110.0 * 3.0 + 70.0 * 15.0 + 2000.0 * 0.3 + 400.0 * 3.75) / 1e6,
        );
        assert!(report.unpriced_models.is_empty());
    }

    #[test]
    fn claude_5_family_is_priced_with_separate_cache_write_rates() {
        let usage = json!({"input_tokens": 1000, "output_tokens": 500,
            "cache_read_input_tokens": 10000, "cache_creation_input_tokens": 3000,
            "cache_creation": {"ephemeral_5m_input_tokens": 1000, "ephemeral_1h_input_tokens": 2000}});
        let text = assistant_with("m1", "claude-opus-5-5", "2026-03-04T10:00:00Z", usage);
        let report = parse_claude_transcript(&text, None, &PriceTable::builtin());
        // Opus 5.5: in 4, out 20, read 0.20, 5m write 5, 1h write 8
        close(
            report.usage.estimated_cost_usd,
            (1000.0 * 4.0 + 500.0 * 20.0 + 10000.0 * 0.2 + 1000.0 * 5.0 + 2000.0 * 8.0) / 1e6,
        );
        assert_eq!(report.usage.cache_write_tokens, 3000);
        assert!(report.unpriced_models.is_empty());
    }

    #[test]
    fn every_claude_model_in_local_logs_has_a_price() {
        let table = PriceTable::builtin();
        for model in [
            "claude-fable-5-2",
            "claude-haiku-5-5",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
        ] {
            assert!(table.lookup(model).is_some(), "{model}");
        }
        assert!(table.lookup("claude-sonnet-4-5-20250929").is_some());
    }

    #[test]
    fn haiku_5_5_prompts_over_100k_use_the_long_context_rates() {
        let short = json!({"input_tokens": 50000, "output_tokens": 1000});
        let long =
            json!({"input_tokens": 90000, "output_tokens": 1000, "cache_read_input_tokens": 20000});
        let text = [
            assistant_with("m1", "claude-haiku-5-5", "2026-03-04T10:00:00Z", short),
            assistant_with("m2", "claude-haiku-5-5", "2026-03-04T10:00:01Z", long),
        ]
        .join("\n");
        let report = parse_claude_transcript(&text, None, &PriceTable::builtin());
        let short_cost = (50000.0 * 0.1 + 1000.0 * 0.5) / 1e6;
        let long_cost = (90000.0 * 0.5 + 1000.0 * 2.5 + 20000.0 * 0.05) / 1e6;
        close(report.usage.estimated_cost_usd, short_cost + long_cost);
    }

    #[test]
    fn fast_mode_uses_fast_rates_and_scales_cache_rates() {
        let usage = json!({"input_tokens": 1000, "output_tokens": 100, "cache_read_input_tokens": 1000, "speed": "fast"});
        let text = assistant_with(
            "m1",
            "claude-opus-5-6",
            "2026-03-04T10:00:00Z",
            usage.clone(),
        );
        let report = parse_claude_transcript(&text, None, &PriceTable::builtin());
        // fast 8/40, cache read 0.2 * (8/4)
        close(
            report.usage.estimated_cost_usd,
            (1000.0 * 8.0 + 100.0 * 40.0 + 1000.0 * 0.4) / 1e6,
        );
        // a model without a published fast price is unpriced, not billed at standard
        let text = assistant_with("m2", "claude-sonnet-5-5", "2026-03-04T10:00:00Z", usage);
        let report = parse_claude_transcript(&text, None, &PriceTable::builtin());
        assert_eq!(report.usage.estimated_cost_usd, 0.0);
        assert_eq!(report.unpriced_models, ["claude-sonnet-5-5 (fast mode)"]);
    }

    #[test]
    fn unknown_models_are_listed_not_priced() {
        let text = [
            assistant("m1", "claude-mystery-9", "2026-03-04T10:00:00Z", 100, 50),
            // a newer minor version than the table knows is not guessed
            assistant("m2", "claude-fable-5-9", "2026-03-04T10:00:00Z", 100, 50),
            assistant("m3", "claude-sonnet-5-5", "2026-03-04T10:00:00Z", 100, 50),
        ]
        .join("\n");
        let report = parse_claude_transcript(&text, None, &PriceTable::builtin());
        assert_eq!(
            report.unpriced_models,
            ["claude-fable-5-9", "claude-mystery-9"]
        );
        assert_eq!(report.usage.input_tokens, 300);
        close(
            report.usage.estimated_cost_usd,
            (100.0 * 2.0 + 50.0 * 10.0 + 1000.0 * 0.1 + 200.0 * 2.5) / 1e6,
        );
    }

    #[test]
    fn claude_day_filter_keeps_only_that_day() {
        let text = [
            assistant("m1", "claude-sonnet-4-5", "2026-03-03T23:59:00Z", 100, 1),
            assistant("m2", "claude-sonnet-4-5", "2026-03-04T00:01:00Z", 7, 1),
        ]
        .join("\n");
        let day = NaiveDate::from_ymd_opt(2026, 3, 4);
        assert_eq!(
            parse_claude_transcript(&text, day, &PriceTable::builtin())
                .usage
                .input_tokens,
            7
        );
    }

    #[test]
    fn price_lookup_matches_exact_id_or_date_suffix_only() {
        let table = PriceTable::builtin();
        assert!(table.lookup("claude-opus-5-5").is_some());
        assert!(table.lookup("claude-opus-5-5-20260101").is_some());
        assert!(table.lookup("claude-opus-5-5-latest").is_some());
        assert!(table.lookup("claude-opus-5-5-preview").is_none());
        assert!(table.lookup("zzz").is_none());
    }

    fn codex_event(ts: &str, input: u64, cached: u64, output: u64) -> String {
        json!({"type": "event_msg", "timestamp": ts, "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": input, "cached_input_tokens": cached,
                "output_tokens": output, "reasoning_output_tokens": 3, "total_tokens": input + output}}}})
        .to_string()
    }

    fn turn_context(model: &str) -> String {
        json!({"type": "turn_context", "payload": {"model": model}}).to_string()
    }

    #[test]
    fn codex_splits_cached_input_and_prices_at_the_session_model() {
        let text = [
            turn_context("gpt-5.3-codex"),
            codex_event("2026-03-04T10:00:00Z", 1000, 400, 50),
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": null}})
                .to_string(),
            codex_event("2026-03-04T10:05:00Z", 3000, 1000, 200),
        ]
        .join("\n");
        let report = parse_codex_session(&text, None, &PriceTable::builtin());
        assert_eq!(report.usage.input_tokens, 2000);
        assert_eq!(report.usage.cache_read_tokens, 1000);
        assert_eq!(report.usage.output_tokens, 200);
        close(
            report.usage.estimated_cost_usd,
            (2000.0 * 1.75 + 200.0 * 14.0 + 1000.0 * 0.175) / 1e6,
        );
        assert!(report.unpriced_models.is_empty());
    }

    #[test]
    fn current_codex_default_model_is_priced_including_long_requests() {
        let cost = |input| {
            let text = [
                turn_context("gpt-6.1-terra"),
                codex_event("2026-03-04T10:00:00Z", input, 0, 1000),
            ]
            .join("\n");
            let report = parse_codex_session(&text, None, &PriceTable::builtin());
            assert!(report.unpriced_models.is_empty());
            report.usage.estimated_cost_usd
        };
        close(cost(100_000), (100_000.0 * 1.0 + 1000.0 * 5.0) / 1e6);
        close(cost(300_000), (300_000.0 * 2.0 + 1000.0 * 7.5) / 1e6);
    }

    #[test]
    fn codex_prices_each_turn_by_its_own_model_when_the_model_switches() {
        let text = [
            turn_context("gpt-5.1"),
            codex_event("2026-03-04T10:00:00Z", 1000, 0, 100),
            turn_context("gpt-5.4-mini"),
            codex_event("2026-03-04T10:05:00Z", 3000, 0, 300),
            turn_context("some-future-model"),
            codex_event("2026-03-04T10:06:00Z", 3500, 0, 320),
        ]
        .join("\n");
        let report = parse_codex_session(&text, None, &PriceTable::builtin());
        close(
            report.usage.estimated_cost_usd,
            (1000.0 * 1.25 + 100.0 * 10.0) / 1e6 + (2000.0 * 0.75 + 200.0 * 4.5) / 1e6,
        );
        assert_eq!(report.usage.input_tokens, 3500);
        assert_eq!(report.unpriced_models, ["some-future-model"]);
    }

    #[test]
    fn codex_day_filter_counts_only_that_days_increase() {
        let text = [
            turn_context("gpt-5.1"),
            codex_event("2026-03-03T10:00:00Z", 1000, 0, 100),
            codex_event("2026-03-04T10:00:00Z", 1500, 0, 160),
        ]
        .join("\n");
        let report = parse_codex_session(
            &text,
            NaiveDate::from_ymd_opt(2026, 3, 4),
            &PriceTable::builtin(),
        );
        assert_eq!(
            (report.usage.input_tokens, report.usage.output_tokens),
            (500, 60)
        );
    }

    #[test]
    fn codex_without_model_is_reported_as_unknown() {
        let text = codex_event("2026-03-04T10:00:00Z", 1500, 0, 160);
        let report = parse_codex_session(&text, None, &PriceTable::builtin());
        assert_eq!(report.usage.estimated_cost_usd, 0.0);
        assert_eq!(report.unpriced_models, ["<unknown>"]);
    }

    fn assert_models_sum_to_total(report: &UsageReport) {
        let mut sum = TokenUsage::default();
        for usage in report.models.values() {
            add_usage(&mut sum, usage);
        }
        assert_eq!(sum.input_tokens, report.usage.input_tokens);
        assert_eq!(sum.output_tokens, report.usage.output_tokens);
        assert_eq!(sum.cache_read_tokens, report.usage.cache_read_tokens);
        assert_eq!(sum.cache_write_tokens, report.usage.cache_write_tokens);
        close(sum.estimated_cost_usd, report.usage.estimated_cost_usd);
        let names: BTreeSet<String> = report
            .models
            .values()
            .flat_map(|u| u.unpriced_models.clone())
            .collect();
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            report.unpriced_models
        );
    }

    #[test]
    fn claude_usage_by_model_sums_to_the_total_after_dedup_and_pricing() {
        let fast = json!({"input_tokens": 10, "output_tokens": 1, "speed": "fast"});
        let text = [
            assistant("m1", "claude-sonnet-4-5", "2026-03-04T10:00:00Z", 100, 5),
            assistant("m1", "claude-sonnet-4-5", "2026-03-04T10:00:01Z", 100, 50),
            assistant("m2", "claude-opus-5-5", "2026-03-04T10:00:02Z", 10, 20),
            assistant("m3", "claude-mystery-9", "2026-03-04T10:00:03Z", 7, 7),
            assistant_with("m4", "claude-sonnet-5-5", "2026-03-04T10:00:04Z", fast),
        ]
        .join("\n");
        let report = parse_claude_transcript(&text, None, &PriceTable::builtin());
        assert_models_sum_to_total(&report);
        let names: Vec<&str> = report.models.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "claude-mystery-9",
                "claude-opus-5-5",
                "claude-sonnet-4-5",
                "claude-sonnet-5-5"
            ]
        );
        // streaming duplicates counted once, within the model
        assert_eq!(report.models["claude-sonnet-4-5"].output_tokens, 50);
        assert_eq!(
            report.models["claude-sonnet-5-5"].unpriced_models,
            ["claude-sonnet-5-5 (fast mode)"]
        );
        assert!(report.models["claude-opus-5-5"].unpriced_models.is_empty());
    }

    #[test]
    fn codex_usage_by_model_sums_to_the_total_when_the_model_switches() {
        let text = [
            turn_context("gpt-5.1"),
            codex_event("2026-03-04T10:00:00Z", 1000, 0, 100),
            turn_context("gpt-5.4-mini"),
            codex_event("2026-03-04T10:05:00Z", 3000, 500, 300),
            turn_context("some-future-model"),
            codex_event("2026-03-04T10:06:00Z", 3500, 500, 320),
        ]
        .join("\n");
        let report = parse_codex_session(&text, None, &PriceTable::builtin());
        assert_models_sum_to_total(&report);
        assert_eq!(report.models.len(), 3);
        assert_eq!(report.models["gpt-5.1"].input_tokens, 1000);
        assert_eq!(report.models["gpt-5.4-mini"].cache_read_tokens, 500);
        assert_eq!(report.models["some-future-model"].estimated_cost_usd, 0.0);
        // a model change inside a day does not change what the day filter keeps
        let day = NaiveDate::from_ymd_opt(2026, 3, 4);
        let filtered = parse_codex_session(&text, day, &PriceTable::builtin());
        assert_eq!(filtered.models, report.models);
    }

    #[test]
    fn requests_without_a_model_are_filed_under_unknown() {
        let text = codex_event("2026-03-04T10:00:00Z", 1500, 0, 160);
        let report = parse_codex_session(&text, None, &PriceTable::builtin());
        assert_eq!(report.models.keys().collect::<Vec<_>>(), ["<unknown>"]);
        assert_models_sum_to_total(&report);
    }

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    /// Two hours ahead of UTC.
    fn ahead() -> OffsetZone {
        OffsetZone::fixed(2 * 3600)
    }

    /// Eight hours behind UTC.
    fn behind() -> OffsetZone {
        OffsetZone::fixed(-8 * 3600)
    }

    /// Clocks go forward by one hour at 2026-03-08T10:00Z (UTC-8 becomes UTC-7).
    fn dst_zone() -> OffsetZone {
        let change = Utc.with_ymd_and_hms(2026, 3, 8, 10, 0, 0).unwrap();
        OffsetZone::new(
            "dst",
            move |t| if t < change { -8 * 3600 } else { -7 * 3600 },
        )
    }

    #[test]
    fn claude_days_are_cut_at_local_midnight_and_add_up_to_the_whole() {
        let text = [
            assistant("m1", "claude-sonnet-4-5", "2026-03-04T21:59:00Z", 1, 1),
            assistant("m2", "claude-opus-5-5", "2026-03-04T22:00:00Z", 10, 1),
            assistant("m3", "claude-sonnet-4-5", "2026-03-05T05:00:00Z", 100, 1),
        ]
        .join("\n");
        let prices = PriceTable::builtin();
        let ahead = parse_claude_days(&text, &ahead(), &prices);
        // 22:00Z is midnight at +2h
        assert_eq!(
            ahead.keys().copied().collect::<Vec<_>>(),
            [day(3, 4), day(3, 5)]
        );
        assert_eq!(ahead[&day(3, 4)].usage.input_tokens, 1);
        assert_eq!(ahead[&day(3, 5)].usage.input_tokens, 110);
        assert_eq!(ahead[&day(3, 5)].models.len(), 2);
        let behind = parse_claude_days(&text, &behind(), &prices);
        // at -8h everything is still 4 March (the last line is 21:00 there)
        assert_eq!(behind.keys().copied().collect::<Vec<_>>(), [day(3, 4)]);
        let whole = parse_claude_transcript(&text, None, &prices);
        for days in [&ahead, &behind] {
            let tokens: u64 = days.values().map(|r| r.usage.input_tokens).sum();
            let cost: f64 = days.values().map(|r| r.usage.estimated_cost_usd).sum();
            assert_eq!(tokens, whole.usage.input_tokens);
            close(cost, whole.usage.estimated_cost_usd);
        }
    }

    #[test]
    fn a_streamed_response_across_local_midnight_counts_once_on_the_day_of_its_last_line() {
        let text = [
            assistant("m1", "claude-sonnet-4-5", "2026-03-04T21:59:59Z", 100, 5),
            assistant("m1", "claude-sonnet-4-5", "2026-03-04T22:00:01Z", 100, 50),
        ]
        .join("\n");
        let days = parse_claude_days(&text, &ahead(), &PriceTable::builtin());
        assert!(!days.contains_key(&day(3, 4)));
        assert_eq!(days[&day(3, 5)].usage.output_tokens, 50);
        assert_eq!(days[&day(3, 5)].usage.input_tokens, 100);
    }

    #[test]
    fn codex_days_are_cut_in_the_zone_and_each_day_gets_its_own_increase() {
        let text = [
            turn_context("gpt-5.1"),
            codex_event("2026-03-04T21:00:00Z", 1000, 0, 100),
            codex_event("2026-03-04T23:00:00Z", 1500, 0, 160),
        ]
        .join("\n");
        let days = parse_codex_days(&text, &ahead(), &PriceTable::builtin());
        assert_eq!(days[&day(3, 4)].usage.input_tokens, 1000);
        assert_eq!(days[&day(3, 5)].usage.input_tokens, 500);
        assert_eq!(days[&day(3, 5)].usage.output_tokens, 60);
        assert_eq!(days[&day(3, 5)].models["gpt-5.1"].input_tokens, 500);
    }

    #[test]
    fn a_zone_that_changes_its_offset_cuts_each_instant_by_the_offset_then() {
        let zone = dst_zone();
        // 07:59Z on 8 March is 23:59 on the 7th; 10:00Z is 03:00 on the 8th (offset changed).
        let at = |h, m| Utc.with_ymd_and_hms(2026, 3, 8, h, m, 0).unwrap();
        assert_eq!(zone.day_of(at(7, 59)), day(3, 7));
        assert_eq!(zone.day_of(at(8, 0)), day(3, 8));
        assert_eq!(zone.day_of(at(10, 0)), day(3, 8));
        // The 8th begins at 08:00Z; the 9th, one hour earlier in the day count, at 07:00Z.
        assert_eq!(zone.midnight(day(3, 8)), at(8, 0));
        assert_eq!(
            zone.midnight(day(3, 9)),
            Utc.with_ymd_and_hms(2026, 3, 9, 7, 0, 0).unwrap()
        );
        // The day of the change is 23 hours long.
        assert_eq!(
            zone.midnight(day(3, 9)) - zone.midnight(day(3, 8)),
            Duration::hours(23)
        );
        assert_eq!(
            ahead().midnight(day(3, 5)),
            Utc.with_ymd_and_hms(2026, 3, 4, 22, 0, 0).unwrap()
        );
    }

    #[test]
    fn the_local_zone_agrees_with_itself_about_where_a_day_begins() {
        let zone = LocalZone;
        let noon = Utc.with_ymd_and_hms(2026, 6, 15, 12, 0, 0).unwrap();
        let today = zone.day_of(noon);
        let start = zone.midnight(today);
        assert_eq!(zone.day_of(start), today);
        assert_eq!(
            zone.day_of(start - Duration::seconds(1)),
            today.pred_opt().unwrap()
        );
    }

    #[test]
    fn a_table_of_days_cuts_like_the_zone_it_was_made_from() {
        // the clocks go forward by an hour at 02:00 UTC on the second day
        let change = Utc.with_ymd_and_hms(2026, 3, 29, 1, 0, 0).unwrap();
        let zone = OffsetZone::new("summer", move |at| if at < change { 3600 } else { 7200 });
        let day = |d| NaiveDate::from_ymd_opt(2026, 3, d).unwrap();
        let table = DayTable::of(&zone, day(27), day(31));
        let sent = serde_json::to_string(&table).unwrap();
        let table: DayTable = serde_json::from_str(&sent).unwrap();
        let start = Utc.with_ymd_and_hms(2026, 3, 27, 0, 0, 0).unwrap();
        for minutes in (0..4 * 24 * 60).step_by(10) {
            let at = start + Duration::minutes(minutes);
            assert_eq!(table.day_of(at), zone.day_of(at), "{at}");
        }
        assert_eq!(table.day_of(start - Duration::days(9)), day(27));
        assert_eq!(table.day_of(start + Duration::days(99)), day(31));
    }

    #[test]
    fn missing_file_is_an_io_error() {
        let err = parse_claude_file(
            Path::new("/nonexistent/x.jsonl"),
            None,
            &PriceTable::builtin(),
        );
        assert!(err.is_err());
    }

    /// A token count of a Codex log: the total so far and the last turn.
    fn codex_count(ordinal: u64, total: u64, last: u64) -> String {
        let figures = |n: u64| json!({"input_tokens": n, "output_tokens": n});
        json!({"type": "event_msg", "ordinal": ordinal, "timestamp": "2026-03-04T10:00:00Z",
            "payload": {"type": "token_count", "info": {
                "total_token_usage": figures(total), "last_token_usage": figures(last)}}})
        .to_string()
    }

    fn codex_log(id: &str, base: Option<(&str, u64)>, counts: &[String]) -> String {
        let mut payload = json!({"id": id});
        if let Some((parent, end)) = base {
            payload["history_base"] = json!({"thread_id": parent, "end_ordinal_exclusive": end});
        }
        let meta = json!({"type": "session_meta", "payload": payload}).to_string();
        let turn = json!({"type": "turn_context", "payload": {}}).to_string();
        [vec![meta, turn], counts.to_vec()].concat().join("\n")
    }

    fn input_of(logs: &[String]) -> u64 {
        let days = parse_codex_conversations(logs, &OffsetZone::fixed(0), &PriceTable::builtin());
        days.values().map(|day| day.usage.input_tokens).sum()
    }

    #[test]
    fn a_fork_does_not_count_the_parents_tokens_again() {
        let parent = codex_log("p", None, &[codex_count(1, 2, 2), codex_count(2, 4, 2)]);
        let fork = codex_log("f", Some(("p", 3)), &[codex_count(4, 6, 2)]);
        assert_eq!(input_of(&[parent.clone(), fork.clone()]), 6);
        assert_eq!(input_of(&[fork, parent]), 6);
    }

    #[test]
    fn a_fork_starts_from_the_parents_total_at_the_fork_point() {
        // The parent went on after the fork; the fork's first figure holds two turns.
        let parent = codex_log("p", None, &[codex_count(1, 4, 4), codex_count(5, 30, 26)]);
        let fork = codex_log("f", Some(("p", 3)), &[codex_count(6, 10, 1)]);
        assert_eq!(input_of(&[parent, fork]), 30 + 6);
    }

    #[test]
    fn a_fork_without_its_parent_counts_from_its_first_turn() {
        let fork = codex_log(
            "f",
            Some(("p", 3)),
            &[codex_count(4, 6, 2), codex_count(5, 9, 3)],
        );
        assert_eq!(input_of(&[fork]), 5);
        let odd = codex_log("f", Some(("p", 3)), &[codex_count(4, 2, 7)]);
        assert_eq!(input_of(&[odd]), 2);
    }

    #[test]
    fn a_first_figure_before_any_turn_of_a_fork_only_repeats_the_parents() {
        let fork = codex_log("f", Some(("p", 3)), &[]);
        let meta = fork.lines().next().unwrap();
        let turn = fork.lines().nth(1).unwrap();
        let log = [meta, &codex_count(3, 4, 2), turn, &codex_count(5, 6, 2)].join("\n");
        assert_eq!(input_of(&[log]), 2);
    }

    /// A log that names its fork but holds a copy of the parent: its lines up to the fork.
    #[test]
    fn a_copied_beginning_is_counted_once() {
        let turn = |id: &str, total: u64| {
            let started = json!({"type": "event_msg",
                "payload": {"type": "task_started", "turn_id": id}})
            .to_string();
            [started, codex_count(1, total, 2)].join("\n")
        };
        let parent_meta = json!({"type": "session_meta", "payload": {"id": "p"}}).to_string();
        let fork_meta =
            json!({"type": "session_meta", "payload": {"id": "f", "forked_from_id": "p"}})
                .to_string();
        let copied = [turn("a", 2), turn("b", 4)].join("\n");
        let parent = [parent_meta.clone(), copied.clone(), turn("c", 6)].join("\n");
        // The fork's own turn has the same figures as the parent's next one.
        let fork = [fork_meta, parent_meta, copied, turn("d", 6)].join("\n");
        assert_eq!(input_of(&[parent.clone(), fork.clone()]), 8);
        assert_eq!(input_of(&[fork.clone(), parent]), 8);
        assert_eq!(input_of(&[fork]), 6);
    }
}
