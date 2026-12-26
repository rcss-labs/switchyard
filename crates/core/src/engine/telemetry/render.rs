//! The figures as an OTLP `ExportMetricsServiceRequest` in JSON. What leaves is built here and
//! only from the values of the spec's table.

use super::{
    builtin, AgentState, Copy, Extra, FailureKind, Histogram, Key, Leaves, LimitRow, TokenRow,
    Total, TurnOutcome, WaitReason, SECONDS_BOUNDS, TOOL_CALL_BOUNDS,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ops::AddAssign;
use switchyard_proto::{AgentKind, LimitWindowId, TelemetryNames};

/// The resource of a request; `service.name` is always `switchyard`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Resource {
    /// `service.version`.
    pub version: String,
    /// `service.instance.id`.
    pub installation_id: String,
    /// `os.type`.
    pub os: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Rendered {
    pub body: String,
    /// How many data points the body has.
    pub figures: u32,
}

/// The most characters of a model's name that leave.
const MODEL_LENGTH: usize = 100;
const CUMULATIVE: u8 = 2;

/// The attributes of one series, which also gives the series their order.
type Attributes = Vec<(&'static str, String)>;

/// A number that a point can hold.
trait Number: std::marker::Copy + AddAssign {
    /// The field of the point; none for a number that JSON cannot say.
    fn field(self) -> Option<(&'static str, Value)>;
}

impl Number for u64 {
    fn field(self) -> Option<(&'static str, Value)> {
        // OTLP writes 64-bit numbers as strings.
        Some(("asInt", Value::String(self.to_string())))
    }
}

impl Number for f64 {
    fn field(self) -> Option<(&'static str, Value)> {
        self.is_finite().then(|| ("asDouble", json!(self)))
    }
}

/// Adds a part to its series; a number that JSON cannot say is left out.
fn add<T: Number>(
    series: &mut BTreeMap<Attributes, Total<T>>,
    attributes: Attributes,
    part: &Total<T>,
) {
    if part.value.field().is_none() {
        return;
    }
    series
        .entry(attributes)
        .and_modify(|total| total.add(part))
        .or_insert(*part);
}

fn merge(series: &mut BTreeMap<Attributes, Histogram>, attributes: Attributes, part: &Histogram) {
    series
        .entry(attributes)
        .and_modify(|total| total.merge(part))
        .or_insert_with(|| part.clone());
}

/// The word the wire has for a kind of tool or a window.
fn word(value: impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(word)) => word,
        _ => "unknown".into(),
    }
}

/// A sum of seconds at the recorder's precision, whole milliseconds. The last digit of a float
/// sum depends on the order of its parts, which folding a removed agent changes, and a total
/// that falls by it is a restart to Prometheus.
fn milliseconds(sum: f64) -> f64 {
    (sum * 1000.0).round() / 1000.0
}

/// A model's name can be a path or an ARN with an account's number: only its last part leaves.
fn model_name(model: &str) -> String {
    let last = model.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = last
        .chars()
        .filter(|c| !c.is_control())
        .take(MODEL_LENGTH)
        .collect();
    if name.is_empty() {
        "unknown".into()
    } else {
        name
    }
}

fn key_values(attributes: &[(&str, String)]) -> Value {
    attributes
        .iter()
        .map(|(key, value)| json!({"key": key, "value": {"stringValue": value}}))
        .collect()
}

fn nanos(time: DateTime<Utc>) -> i64 {
    time.timestamp_nanos_opt().unwrap_or_default().max(0)
}

/// The metrics of one request while they are built.
struct Metrics {
    at: i64,
    list: Vec<Value>,
    figures: u32,
}

impl Metrics {
    fn push(&mut self, name: &str, unit: &str, kind: &str, data: Value) {
        let points = data["dataPoints"].as_array().map_or(0, Vec::len);
        if points == 0 {
            return;
        }
        self.figures += points as u32;
        let mut metric = json!({"name": name, "unit": unit});
        metric[kind] = data;
        self.list.push(metric);
    }

    /// A point of a gauge has no start: Prometheus would put a false 0 there.
    fn gauge<T: Number>(&mut self, name: &str, unit: &str, series: BTreeMap<Attributes, T>) {
        let points: Vec<Value> = series
            .into_iter()
            .filter_map(|(attributes, value)| {
                let (field, value) = value.field()?;
                let mut point = json!({
                    "attributes": key_values(&attributes),
                    "timeUnixNano": self.at.to_string(),
                });
                point[field] = value;
                Some(point)
            })
            .collect();
        self.push(name, unit, "gauge", json!({"dataPoints": points}));
    }

    /// A point of a running total: its start is strictly before its time. A series that began
    /// after the time of the copy (the clock went back) gets no start: one made up from the
    /// time would move with every send.
    fn running(&self, attributes: &Attributes, since: DateTime<Utc>) -> Value {
        let mut point = json!({
            "attributes": key_values(attributes),
            "timeUnixNano": self.at.to_string(),
        });
        let since = nanos(since);
        if since <= self.at {
            let start = since.min(self.at - 1_000_000);
            point["startTimeUnixNano"] = json!(start.to_string());
        }
        point
    }

    fn sum<T: Number>(&mut self, name: &str, unit: &str, series: BTreeMap<Attributes, Total<T>>) {
        let points: Vec<Value> = series
            .into_iter()
            .filter_map(|(attributes, total)| {
                // Finite parts can add up to more than a number holds.
                let (field, value) = total.value.field()?;
                let mut point = self.running(&attributes, total.since);
                point[field] = value;
                Some(point)
            })
            .collect();
        let data = json!({
            "aggregationTemporality": CUMULATIVE,
            "isMonotonic": true,
            "dataPoints": points,
        });
        self.push(name, unit, "sum", data);
    }

    fn histogram(
        &mut self,
        name: &str,
        unit: &str,
        bounds: &[f64],
        series: BTreeMap<Attributes, Histogram>,
    ) {
        let points: Vec<Value> = series
            .into_iter()
            .map(|(attributes, histogram)| {
                let mut point = self.running(&attributes, histogram.since);
                point["count"] = json!(histogram.count.to_string());
                if histogram.sum.is_finite() {
                    point["sum"] = json!(milliseconds(histogram.sum));
                }
                point["bucketCounts"] = histogram.buckets.iter().map(u64::to_string).collect();
                point["explicitBounds"] = json!(bounds);
                point
            })
            .collect();
        let data = json!({
            "aggregationTemporality": CUMULATIVE,
            "dataPoints": points,
        });
        self.push(name, unit, "histogram", data);
    }
}

/// What the switches and the tools' own telemetry let out.
struct Filter<'a> {
    names: &'a TelemetryNames,
    leaves: &'a BTreeMap<AgentKind, Leaves>,
}

/// `repository` of an agent without one.
const NO_REPOSITORY: &str = "none";

impl Filter<'_> {
    fn leaves(&self, agent: AgentKind) -> Leaves {
        self.leaves.get(&agent).copied().unwrap_or_default()
    }

    /// The attributes that say whose figure it is, then `more`. None for what a removed agent
    /// added while agents are named: its named series ends, and adding it to a nameless one
    /// would count it twice.
    fn of(&self, key: &Key, more: &[(&'static str, &str)]) -> Option<Attributes> {
        let mut attributes = vec![("agent", word(key.agent))];
        // Two live agents with the same name, host and repository share one series. That is
        // accepted; removing one of them then makes the series fall.
        if self.names.agents {
            attributes.push(("agent_name", key.session.as_ref()?.name.clone()));
        }
        if self.names.repositories {
            // Always there: without it the figures would be the series that holds everything
            // while the switch is off, and that series would fall.
            let repository = key.repository.as_deref().unwrap_or(NO_REPOSITORY);
            attributes.push(("repository", repository.into()));
        }
        attributes.push(("host", self.host(&key.host)));
        attributes.extend(more.iter().map(|(k, v)| (*k, v.to_string())));
        Some(attributes)
    }

    fn host(&self, host: &str) -> String {
        if self.names.hosts || host == "local" {
            host.into()
        } else {
            "host".into()
        }
    }

    fn name<'a>(&self, name: &'a str, built_in: fn(&str) -> bool) -> &'a str {
        if self.names.custom_tools || built_in(name) {
            name
        } else {
            "custom"
        }
    }
}

fn state_word(state: AgentState) -> &'static str {
    match state {
        AgentState::Preparing => "preparing",
        AgentState::Working => "working",
        AgentState::Waiting => "waiting",
        AgentState::Review => "review",
        AgentState::Limit => "limit",
        AgentState::Done => "done",
        AgentState::Failed => "failed",
    }
}

fn reason_word(reason: WaitReason) -> &'static str {
    match reason {
        WaitReason::Question => "question",
        WaitReason::YourTurn => "your_turn",
        WaitReason::Terminal => "terminal",
        WaitReason::Interrupted => "interrupted",
    }
}

fn outcome_word(outcome: TurnOutcome) -> &'static str {
    match outcome {
        TurnOutcome::Ok => "ok",
        TurnOutcome::Error => "error",
        TurnOutcome::Interrupted => "interrupted",
    }
}

fn agent_figures(metrics: &mut Metrics, copy: &Copy, filter: &Filter) {
    let mut agents = BTreeMap::new();
    for ((key, state), count) in &copy.agents {
        if let Some(attributes) = filter.of(key, &[("state", state_word(*state))]) {
            *agents.entry(attributes).or_insert(0u64) += count;
        }
    }
    metrics.gauge("switchyard.agents", "{agent}", agents);

    let mut time = BTreeMap::new();
    for ((key, state), total) in &copy.time {
        if let Some(attributes) = filter.of(key, &[("state", state_word(*state))]) {
            add(&mut time, attributes, total);
        }
    }
    for total in time.values_mut() {
        total.value = milliseconds(total.value);
    }
    metrics.sum("switchyard.agent.time", "s", time);

    let mut waits = BTreeMap::new();
    for ((key, reason), histogram) in &copy.waits {
        if let Some(attributes) = filter.of(key, &[("reason", reason_word(*reason))]) {
            merge(&mut waits, attributes, histogram);
        }
    }
    metrics.histogram("switchyard.wait.duration", "s", &SECONDS_BOUNDS, waits);

    let mut turns = BTreeMap::new();
    for ((key, outcome), histogram) in &copy.turns {
        if let Some(attributes) = filter.of(key, &[("outcome", outcome_word(*outcome))]) {
            merge(&mut turns, attributes, histogram);
        }
    }
    metrics.histogram("switchyard.turn.duration", "s", &SECONDS_BOUNDS, turns);

    let mut turn_tool_calls = BTreeMap::new();
    for (key, histogram) in &copy.turn_tool_calls {
        if let Some(attributes) = filter.of(key, &[]) {
            merge(&mut turn_tool_calls, attributes, histogram);
        }
    }
    metrics.histogram(
        "switchyard.turn.tool_calls",
        "{call}",
        &TOOL_CALL_BOUNDS,
        turn_tool_calls,
    );

    let mut tool_calls = BTreeMap::new();
    for ((key, tool, failed), total) in &copy.tool_calls {
        if filter.leaves(key.agent).tool_calls {
            continue;
        }
        let tool = filter.name(tool, builtin::is_tool);
        let failed = if *failed { "true" } else { "false" };
        if let Some(attributes) = filter.of(key, &[("tool", tool), ("failed", failed)]) {
            add(&mut tool_calls, attributes, total);
        }
    }
    metrics.sum("switchyard.tool.calls", "{call}", tool_calls);

    let mut subagents = BTreeMap::new();
    for ((key, kind), total) in &copy.subagents {
        if filter.leaves(key.agent).subagents {
            continue;
        }
        let kind = filter.name(kind, builtin::is_subagent);
        if let Some(attributes) = filter.of(key, &[("type", kind)]) {
            add(&mut subagents, attributes, total);
        }
    }
    metrics.sum("switchyard.subagents", "{subagent}", subagents);
}

fn token_figures(metrics: &mut Metrics, rows: &[TokenRow], filter: &Filter) {
    let mut tokens = BTreeMap::new();
    let mut cost = BTreeMap::new();
    for row in rows {
        let leaves = filter.leaves(row.agent);
        let agent = word(row.agent);
        let model = model_name(&row.model);
        let part = |value| Total {
            since: row.since,
            value,
        };
        if !leaves.tokens {
            // All four, also when 0: the series of a row share its `since`.
            for (kind, count) in [
                ("input", row.input),
                ("output", row.output),
                ("cache_read", row.cache_read),
                ("cache_write", row.cache_write),
            ] {
                let attributes = vec![
                    ("agent", agent.clone()),
                    ("model", model.clone()),
                    ("type", kind.into()),
                ];
                add(&mut tokens, attributes, &part(count));
            }
        }
        if !leaves.cost {
            let attributes = vec![("agent", agent), ("model", model)];
            let dollars = Total {
                since: row.since,
                value: row.cost_usd,
            };
            add(&mut cost, attributes, &dollars);
        }
    }
    metrics.sum("switchyard.tokens", "{token}", tokens);
    metrics.sum("switchyard.cost", "{USD}", cost);
    if let Some(cost) = metrics.list.last_mut() {
        if cost["name"] == "switchyard.cost" {
            cost["description"] = json!("Estimated cost in US dollars");
        }
    }
}

fn failure_figures(metrics: &mut Metrics, copy: &Copy, filter: &Filter) {
    let mut failures = BTreeMap::new();
    for ((key, kind), total) in &copy.failures {
        let kind = match kind {
            FailureKind::Turn => "turn",
            FailureKind::Agent => "agent",
        };
        if let Some(attributes) = filter.of(key, &[("kind", kind)]) {
            add(&mut failures, attributes, total);
        }
    }
    metrics.sum("switchyard.failures", "{failure}", failures);

    let mut stops = BTreeMap::new();
    for (key, total) in &copy.limit_stops {
        if let Some(attributes) = filter.of(key, &[]) {
            add(&mut stops, attributes, total);
        }
    }
    metrics.sum("switchyard.limit.stops", "{stop}", stops);
}

fn limit_figures(metrics: &mut Metrics, rows: &[LimitRow], filter: &Filter) {
    let mut used = BTreeMap::new();
    for row in rows.iter().filter(|row| row.used.is_finite()) {
        let host = row.host.as_deref().unwrap_or("local");
        let window = match (row.window, row.minutes) {
            (LimitWindowId::Other, minutes) if minutes > 0 => format!("other_{minutes}m"),
            (window, _) => word(window),
        };
        let attributes = vec![
            ("agent", word(row.agent)),
            ("host", filter.host(host)),
            ("window", window),
        ];
        // A gauge must not be added up: of rows that look alike the higher use counts.
        let most = used.entry(attributes).or_insert(row.used);
        *most = f64::max(*most, row.used);
    }
    metrics.gauge("switchyard.limit.used", "1", used);
}

/// Two renders of one copy are equal byte for byte.
pub(crate) fn render(
    copy: &Copy,
    extra: &Extra,
    names: &TelemetryNames,
    leaves: &BTreeMap<AgentKind, Leaves>,
    resource: &Resource,
) -> Rendered {
    let filter = Filter { names, leaves };
    let mut metrics = Metrics {
        at: nanos(copy.at),
        list: Vec::new(),
        figures: 0,
    };
    agent_figures(&mut metrics, copy, &filter);
    token_figures(&mut metrics, &extra.tokens, &filter);
    failure_figures(&mut metrics, copy, &filter);
    limit_figures(&mut metrics, &extra.limits, &filter);
    let resource = [
        ("service.name", "switchyard".to_string()),
        ("service.version", resource.version.clone()),
        ("service.instance.id", resource.installation_id.clone()),
        ("os.type", resource.os.clone()),
    ];
    let body = json!({"resourceMetrics": [{
        "resource": {"attributes": key_values(&resource)},
        "scopeMetrics": [{"scope": {"name": "switchyard"}, "metrics": metrics.list}],
    }]});
    Rendered {
        body: body.to_string(),
        figures: metrics.figures,
    }
}

/// As `render`; a body above `most_bytes` is built again without the names of agents, which the
/// second value says.
pub(crate) fn render_within(
    copy: &Copy,
    extra: &Extra,
    names: &TelemetryNames,
    leaves: &BTreeMap<AgentKind, Leaves>,
    resource: &Resource,
    most_bytes: usize,
) -> (Rendered, bool) {
    let whole = render(copy, extra, names, leaves, resource);
    if whole.body.len() <= most_bytes || !names.agents {
        return (whole, false);
    }
    let without = TelemetryNames {
        agents: false,
        ..names.clone()
    };
    (render(copy, extra, &without, leaves, resource), true)
}

#[cfg(test)]
mod tests {
    use super::super::SessionFacts;
    use super::*;

    fn at(second: u32) -> DateTime<Utc> {
        format!("2026-12-26T10:00:{second:02}Z").parse().unwrap()
    }

    fn total<T>(value: T) -> Total<T> {
        Total {
            since: at(0),
            value,
        }
    }

    fn histogram(bounds: usize, bucket: usize, sum: f64) -> Histogram {
        let mut buckets = vec![0; bounds + 1];
        buckets[bucket] = 1;
        Histogram {
            since: at(0),
            buckets,
            sum,
            count: 1,
        }
    }

    fn key(agent: AgentKind, id: &str, name: &str, host: &str, repository: &str) -> Key {
        Key {
            agent,
            host: host.into(),
            repository: Some(repository.into()),
            session: Some(SessionFacts {
                id: id.into(),
                name: name.into(),
            }),
        }
    }

    fn claude() -> Key {
        key(AgentKind::Claude, "id-one", "one", "local", "repo-one")
    }

    fn codex() -> Key {
        key(AgentKind::Codex, "id-two", "two", "box", "repo-two")
    }

    /// One of every figure, for each of the keys.
    fn copy(keys: &[Key]) -> Copy {
        let mut copy = Copy {
            at: at(30),
            started_at: at(0),
            ..Default::default()
        };
        for key in keys {
            let k = || key.clone();
            copy.agents.insert((k(), AgentState::Working), 1);
            copy.time.insert((k(), AgentState::Working), total(12.5));
            copy.waits
                .insert((k(), WaitReason::Question), histogram(12, 2, 10.0));
            copy.turns
                .insert((k(), TurnOutcome::Ok), histogram(12, 4, 40.0));
            copy.turn_tool_calls.insert(k(), histogram(9, 3, 3.0));
            copy.tool_calls
                .insert((k(), "Bash".into(), false), total(3));
            copy.subagents.insert((k(), "Explore".into()), total(1));
            copy.failures.insert((k(), FailureKind::Turn), total(1));
            copy.limit_stops.insert(k(), total(1));
        }
        copy
    }

    fn limit(agent: AgentKind, host: Option<&str>, used: f64) -> LimitRow {
        LimitRow {
            agent,
            host: host.map(Into::into),
            window: LimitWindowId::FiveHours,
            minutes: 300,
            used,
        }
    }

    fn extra() -> Extra {
        let row = |agent, model: &str| TokenRow {
            since: at(0),
            agent,
            model: model.into(),
            input: 1200,
            output: 300,
            cache_read: 50,
            cache_write: 0,
            cost_usd: 0.25,
        };
        Extra {
            tokens: vec![
                row(AgentKind::Claude, "model-a"),
                row(AgentKind::Codex, "model-b"),
            ],
            limits: vec![
                limit(AgentKind::Claude, None, 0.5),
                limit(AgentKind::Codex, Some("box"), 0.25),
            ],
        }
    }

    fn resource() -> Resource {
        Resource {
            version: "0.0.0-test".into(),
            installation_id: "install-1".into(),
            os: "linux".into(),
        }
    }

    fn all_names() -> TelemetryNames {
        TelemetryNames {
            agents: true,
            repositories: true,
            hosts: true,
            custom_tools: true,
        }
    }

    fn rendered(copy: &Copy, extra: &Extra, names: &TelemetryNames) -> Rendered {
        render(copy, extra, names, &BTreeMap::new(), &resource())
    }

    fn metrics(body: &str) -> Vec<Value> {
        let body: Value = serde_json::from_str(body).unwrap();
        body["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array()
            .unwrap()
            .clone()
    }

    /// The data points of one metric; none when it is not in the body.
    fn points(body: &str, name: &str) -> Vec<Value> {
        let metrics = metrics(body);
        let Some(metric) = metrics.iter().find(|m| m["name"] == name) else {
            return Vec::new();
        };
        ["gauge", "sum", "histogram"]
            .iter()
            .find_map(|kind| metric[kind]["dataPoints"].as_array())
            .unwrap()
            .clone()
    }

    fn all_points(body: &str) -> Vec<Value> {
        let names: Vec<String> = metrics(body)
            .iter()
            .map(|m| m["name"].as_str().unwrap().into())
            .collect();
        names.iter().flat_map(|name| points(body, name)).collect()
    }

    fn attribute<'a>(point: &'a Value, key: &str) -> Option<&'a str> {
        point["attributes"]
            .as_array()?
            .iter()
            .find(|a| a["key"] == key)?["value"]["stringValue"]
            .as_str()
    }

    #[test]
    fn a_request_reads_as_the_fixture() {
        let out = rendered(&copy(&[claude()]), &extra(), &all_names());
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/telemetry_request.json"
        ))
        .unwrap();
        assert_eq!(serde_json::from_str::<Value>(&out.body).unwrap(), fixture);
        assert_eq!(out.figures as usize, all_points(&out.body).len());
    }

    #[test]
    fn two_renders_of_one_copy_are_the_same_bytes() {
        let copy = copy(&[claude(), codex()]);
        let mut turned = extra();
        turned.tokens.reverse();
        turned.limits.reverse();
        let first = rendered(&copy, &extra(), &all_names());
        assert_eq!(first, rendered(&copy, &turned, &all_names()));
        assert!(first.figures > 0);
    }

    #[test]
    fn big_numbers_are_strings_and_totals_say_so() {
        let mut copy = copy(&[claude()]);
        copy.tool_calls
            .insert((claude(), "Bash".into(), false), total(u64::MAX / 2));
        let out = rendered(&copy, &extra(), &all_names());
        assert_eq!(
            points(&out.body, "switchyard.tool.calls")[0]["asInt"],
            json!((u64::MAX / 2).to_string())
        );
        for metric in metrics(&out.body) {
            if let Some(sum) = metric.get("sum") {
                assert_eq!(sum["aggregationTemporality"], 2, "{metric}");
                assert_eq!(sum["isMonotonic"], true, "{metric}");
            }
            if let Some(histogram) = metric.get("histogram") {
                assert_eq!(histogram["aggregationTemporality"], 2, "{metric}");
                let point = &histogram["dataPoints"][0];
                assert!(point["count"].is_string());
                assert!(point["bucketCounts"][0].is_string());
                let bounds = point["explicitBounds"].as_array().unwrap().len();
                assert_eq!(point["bucketCounts"].as_array().unwrap().len(), bounds + 1);
                let expected = if metric["name"] == "switchyard.turn.tool_calls" {
                    TOOL_CALL_BOUNDS.len()
                } else {
                    SECONDS_BOUNDS.len()
                };
                assert_eq!(bounds, expected);
            }
        }
        for point in all_points(&out.body) {
            assert!(point["timeUnixNano"].is_string());
        }
    }

    #[test]
    fn units_are_those_of_the_notes() {
        let out = rendered(&copy(&[claude()]), &extra(), &all_names());
        let units: Vec<(String, String)> = metrics(&out.body)
            .iter()
            .map(|m| {
                (
                    m["name"].as_str().unwrap().into(),
                    m["unit"].as_str().unwrap().into(),
                )
            })
            .collect();
        let expected = [
            ("switchyard.agents", "{agent}"),
            ("switchyard.agent.time", "s"),
            ("switchyard.wait.duration", "s"),
            ("switchyard.turn.duration", "s"),
            ("switchyard.turn.tool_calls", "{call}"),
            ("switchyard.tool.calls", "{call}"),
            ("switchyard.subagents", "{subagent}"),
            ("switchyard.tokens", "{token}"),
            ("switchyard.cost", "{USD}"),
            ("switchyard.failures", "{failure}"),
            ("switchyard.limit.stops", "{stop}"),
            ("switchyard.limit.used", "1"),
        ]
        .map(|(name, unit)| (name.to_string(), unit.to_string()));
        assert_eq!(units, expected);
    }

    #[test]
    fn a_start_is_before_its_point() {
        let mut copy = copy(&[claude(), codex()]);
        // A series that appeared at the very moment of the copy, and two parts of one series.
        let since = |second| Total {
            since: at(second),
            value: 1,
        };
        copy.limit_stops.insert(claude(), since(30));
        let mut second = claude();
        second.session = Some(SessionFacts {
            id: "id-three".into(),
            name: "three".into(),
        });
        copy.failures
            .insert((claude(), FailureKind::Turn), since(10));
        copy.failures.insert((second, FailureKind::Turn), since(5));
        let out = rendered(&copy, &extra(), &TelemetryNames::default());
        let nanos = |v: &Value| v.as_str().unwrap().parse::<i64>().unwrap();
        for metric in metrics(&out.body) {
            let name = metric["name"].as_str().unwrap();
            for point in points(&out.body, name) {
                let time = nanos(&point["timeUnixNano"]);
                assert_eq!(time, at(30).timestamp_nanos_opt().unwrap());
                if metric.get("gauge").is_some() {
                    assert!(point.get("startTimeUnixNano").is_none(), "{name}");
                } else {
                    assert!(nanos(&point["startTimeUnixNano"]) <= time - 1_000_000);
                }
            }
        }
        // Parts that are added up take the earliest start.
        let failures = points(&out.body, "switchyard.failures");
        let earliest = at(5).timestamp_nanos_opt().unwrap().to_string();
        assert_eq!(failures[0]["startTimeUnixNano"], json!(earliest));
    }

    /// What a removed agent added: its host and repository, but no session.
    fn removed() -> Key {
        Key {
            session: None,
            ..claude()
        }
    }

    #[test]
    fn without_names_agents_are_summed() {
        let other = key(AgentKind::Claude, "id-three", "three", "local", "repo-one");
        let mut copy = copy(&[claude(), other]);
        copy.time
            .insert((removed(), AgentState::Working), total(1.0));
        let out = rendered(&copy, &Extra::default(), &TelemetryNames::default());

        let time = points(&out.body, "switchyard.agent.time");
        assert_eq!(time.len(), 1);
        assert_eq!(time[0]["asDouble"], 26.0);
        assert_eq!(attribute(&time[0], "host"), Some("local"));
        assert_eq!(attribute(&time[0], "agent_name"), None);
        assert_eq!(attribute(&time[0], "repository"), None);
        assert_eq!(points(&out.body, "switchyard.agents")[0]["asInt"], "2");
        let waits = points(&out.body, "switchyard.wait.duration");
        assert_eq!(waits.len(), 1);
        assert_eq!(waits[0]["count"], "2");
        assert_eq!(waits[0]["sum"], 20.0);
        assert_eq!(waits[0]["bucketCounts"][2], "2");
        assert_eq!(points(&out.body, "switchyard.tool.calls")[0]["asInt"], "6");
    }

    #[test]
    fn with_names_of_agents_a_removed_agents_series_ends() {
        let copy = copy(&[removed()]);
        let names = TelemetryNames {
            agents: true,
            ..Default::default()
        };
        assert_eq!(rendered(&copy, &Extra::default(), &names).figures, 0);
        let off = rendered(&copy, &Extra::default(), &TelemetryNames::default());
        assert_eq!(off.figures, 9);
    }

    #[test]
    fn each_switch_lets_through_its_own_name_only() {
        let marked = key(
            AgentKind::Claude,
            "MARK-id",
            "MARK-name",
            "MARK-host",
            "MARK-repo",
        );
        let mut copy = copy(std::slice::from_ref(&marked));
        copy.tool_calls
            .insert((marked.clone(), "MARK-tool".into(), false), total(1));
        copy.subagents
            .insert((marked, "MARK-type".into()), total(1));
        let mut extra = extra();
        extra.limits[0].host = Some("MARK-host".into());

        let marks = [
            "MARK-name",
            "MARK-repo",
            "MARK-host",
            "MARK-tool",
            "MARK-type",
        ];
        let off = TelemetryNames::default;
        let table: [(TelemetryNames, &[&str]); 5] = [
            (off(), &[]),
            (
                TelemetryNames {
                    agents: true,
                    ..off()
                },
                &["MARK-name"],
            ),
            (
                TelemetryNames {
                    repositories: true,
                    ..off()
                },
                &["MARK-repo"],
            ),
            (
                TelemetryNames {
                    hosts: true,
                    ..off()
                },
                &["MARK-host"],
            ),
            (
                TelemetryNames {
                    custom_tools: true,
                    ..off()
                },
                &["MARK-tool", "MARK-type"],
            ),
        ];
        for (names, through) in table {
            let body = rendered(&copy, &extra, &names).body;
            for mark in marks {
                assert_eq!(
                    body.contains(mark),
                    through.contains(&mark),
                    "{mark} with {names:?}"
                );
            }
            assert!(!body.contains("MARK-id"));
        }
    }

    /// Each value of one attribute of a metric, with its count.
    fn counts(body: &str, metric: &str, key: &str) -> Vec<(String, String)> {
        points(body, metric)
            .iter()
            .map(|p| {
                let value = p["asInt"].as_str().unwrap().to_string();
                (attribute(p, key).unwrap().to_string(), value)
            })
            .collect()
    }

    fn pair(name: &str, value: &str) -> (String, String) {
        (name.into(), value.into())
    }

    #[test]
    fn a_custom_tool_is_custom() {
        let mut copy = copy(&[claude()]);
        copy.tool_calls.clear();
        copy.subagents.clear();
        for tool in ["Bash", "my_tool", "other", "their_tool"] {
            copy.tool_calls
                .insert((claude(), tool.into(), false), total(1));
        }
        for kind in ["Explore", "explore", "reviewer"] {
            copy.subagents.insert((claude(), kind.into()), total(1));
        }
        let off = rendered(&copy, &Extra::default(), &TelemetryNames::default()).body;
        assert_eq!(
            counts(&off, "switchyard.tool.calls", "tool"),
            [pair("Bash", "1"), pair("custom", "3")]
        );
        assert_eq!(
            counts(&off, "switchyard.subagents", "type"),
            [pair("Explore", "1"), pair("custom", "2")]
        );
        let on = rendered(&copy, &Extra::default(), &all_names()).body;
        assert_eq!(
            counts(&on, "switchyard.tool.calls", "tool"),
            [
                pair("Bash", "1"),
                pair("my_tool", "1"),
                pair("other", "1"),
                pair("their_tool", "1")
            ]
        );
    }

    #[test]
    fn an_mcp_tool_is_never_built_in() {
        assert!(builtin::is_tool("Bash"));
        assert!(builtin::is_tool("apply_patch"));
        assert!(builtin::is_subagent("general-purpose"));
        assert!(builtin::is_subagent("explorer"));
        for name in ["mcp__server__Bash", "mcp__Read", "bash", "other", ""] {
            assert!(!builtin::is_tool(name), "{name}");
            assert!(!builtin::is_subagent(name), "{name}");
        }
    }

    /// The tools of the agents that a metric has points of.
    fn agents_of(body: &str, metric: &str) -> Vec<String> {
        let mut agents: Vec<String> = points(body, metric)
            .iter()
            .map(|p| attribute(p, "agent").unwrap().to_string())
            .collect();
        agents.sort();
        agents.dedup();
        agents
    }

    /// Both tools' figures, with `leaves` for one of them.
    fn leaving(kind: AgentKind, leaves: Leaves) -> String {
        let copy = copy(&[claude(), codex()]);
        let leaves = BTreeMap::from([(kind, leaves)]);
        let names = TelemetryNames::default();
        render(&copy, &extra(), &names, &leaves, &resource()).body
    }

    #[test]
    fn what_a_tool_sends_itself_is_left_out_of_its_agents_only() {
        let body = leaving(
            AgentKind::Claude,
            Leaves {
                tokens: true,
                cost: true,
                ..Default::default()
            },
        );
        assert_eq!(agents_of(&body, "switchyard.tokens"), ["codex"]);
        assert_eq!(agents_of(&body, "switchyard.cost"), ["codex"]);
        for metric in [
            "switchyard.agent.time",
            "switchyard.wait.duration",
            "switchyard.tool.calls",
            "switchyard.subagents",
        ] {
            assert_eq!(agents_of(&body, metric), ["claude", "codex"], "{metric}");
        }
    }

    #[test]
    fn tool_calls_and_subagents_are_left_out_separately() {
        let tools = Leaves {
            tool_calls: true,
            ..Default::default()
        };
        let body = leaving(AgentKind::Codex, tools);
        assert_eq!(agents_of(&body, "switchyard.tool.calls"), ["claude"]);
        for metric in ["switchyard.subagents", "switchyard.turn.tool_calls"] {
            assert_eq!(agents_of(&body, metric), ["claude", "codex"], "{metric}");
        }
        let subagents = Leaves {
            subagents: true,
            ..Default::default()
        };
        let body = leaving(AgentKind::Claude, subagents);
        assert_eq!(agents_of(&body, "switchyard.subagents"), ["codex"]);
        assert_eq!(
            agents_of(&body, "switchyard.tool.calls"),
            ["claude", "codex"]
        );
    }

    #[test]
    fn codex_keeps_its_cost() {
        let leaves = Leaves {
            tokens: true,
            tool_calls: true,
            ..Default::default()
        };
        let body = leaving(AgentKind::Codex, leaves);
        assert_eq!(agents_of(&body, "switchyard.tokens"), ["claude"]);
        assert_eq!(agents_of(&body, "switchyard.cost"), ["claude", "codex"]);
    }

    #[test]
    fn a_token_row_has_all_four_types_and_its_cost() {
        let mut extra = extra();
        extra.tokens.truncate(1);
        let row = &mut extra.tokens[0];
        (row.input, row.output, row.cache_read, row.cost_usd) = (0, 0, 0, 0.0);
        let body = rendered(&Copy::default(), &extra, &TelemetryNames::default()).body;
        assert_eq!(
            counts(&body, "switchyard.tokens", "type"),
            ["cache_read", "cache_write", "input", "output"].map(|kind| pair(kind, "0"))
        );
        assert_eq!(points(&body, "switchyard.cost")[0]["asDouble"], 0.0);
    }

    #[test]
    fn a_request_that_is_too_large_loses_the_names_of_agents() {
        let keys: Vec<Key> = (0..20)
            .map(|n| {
                let name = format!("MARK-name-{n}");
                key(AgentKind::Claude, "id", &name, "local", "repo")
            })
            .collect();
        let copy = copy(&keys);
        let names = all_names();
        let whole = rendered(&copy, &Extra::default(), &names);
        let within = |most| {
            render_within(
                &copy,
                &Extra::default(),
                &names,
                &BTreeMap::new(),
                &resource(),
                most,
            )
        };
        assert_eq!(within(whole.body.len()), (whole.clone(), false));
        let (smaller, without) = within(whole.body.len() - 1);
        assert!(without);
        assert!(smaller.body.len() < whole.body.len());
        assert!(!smaller.body.contains("MARK-name"));
        assert!(smaller.body.contains("repo"), "the other names stay");
        // Still too large: what there is.
        assert_eq!(within(1), (smaller, true));
    }

    #[test]
    fn nothing_but_the_tables_attributes_is_in_a_request() {
        let out = rendered(&copy(&[claude(), codex()]), &extra(), &all_names());
        let allowed = [
            "agent",
            "agent_name",
            "repository",
            "host",
            "state",
            "reason",
            "outcome",
            "tool",
            "failed",
            "type",
            "model",
            "kind",
            "window",
        ];
        for point in all_points(&out.body) {
            for attribute in point["attributes"].as_array().unwrap() {
                let key = attribute["key"].as_str().unwrap();
                assert!(allowed.contains(&key), "{key}");
            }
        }
    }

    #[test]
    fn no_id_of_an_agent_is_in_a_request() {
        let out = rendered(&copy(&[claude(), codex()]), &extra(), &all_names());
        assert!(!out.body.contains("id-one"));
        assert!(!out.body.contains("id-two"));
        assert!(out.figures > 0);
    }

    #[test]
    fn a_number_that_is_none_is_not_sent() {
        let mut copy = copy(&[claude(), codex()]);
        copy.time
            .insert((claude(), AgentState::Working), total(f64::NAN));
        copy.waits.insert(
            (claude(), WaitReason::Question),
            histogram(12, 2, f64::INFINITY),
        );
        let mut extra = extra();
        extra.tokens[0].cost_usd = f64::NAN;
        extra.limits[0].used = f64::INFINITY;
        let body = rendered(&copy, &extra, &TelemetryNames::default()).body;
        assert!(!body.contains("null"), "{body}");
        assert_eq!(agents_of(&body, "switchyard.agent.time"), ["codex"]);
        assert_eq!(agents_of(&body, "switchyard.cost"), ["codex"]);
        assert_eq!(agents_of(&body, "switchyard.limit.used"), ["codex"]);
        let waits = points(&body, "switchyard.wait.duration");
        assert!(waits[0].get("sum").is_none());
    }

    /// The `window` or `host` of each limit and its use.
    fn limits_by(limits: Vec<LimitRow>, key: &str) -> Vec<(String, Value)> {
        let extra = Extra {
            limits,
            ..Default::default()
        };
        let body = rendered(&Copy::default(), &extra, &TelemetryNames::default()).body;
        points(&body, "switchyard.limit.used")
            .iter()
            .map(|p| {
                (
                    attribute(p, key).unwrap().to_string(),
                    p["asDouble"].clone(),
                )
            })
            .collect()
    }

    #[test]
    fn limits_that_look_alike_keep_the_higher_use() {
        let limits = vec![
            limit(AgentKind::Claude, None, 0.2),
            limit(AgentKind::Claude, Some("a"), 0.7),
            limit(AgentKind::Claude, Some("b"), 0.4),
        ];
        assert_eq!(
            limits_by(limits, "host"),
            [("host".into(), json!(0.7)), ("local".into(), json!(0.2))]
        );
    }

    #[test]
    fn other_limit_windows_are_told_apart_by_their_minutes() {
        let other = |minutes, used| LimitRow {
            window: LimitWindowId::Other,
            minutes,
            ..limit(AgentKind::Codex, None, used)
        };
        let limits = vec![other(1440, 0.1), other(60, 0.2), other(0, 0.3)];
        assert_eq!(
            limits_by(limits, "window"),
            [
                ("other".into(), json!(0.3)),
                ("other_1440m".into(), json!(0.1)),
                ("other_60m".into(), json!(0.2)),
            ]
        );
    }

    #[test]
    fn a_long_model_name_is_cut() {
        let mut extra = extra();
        extra.tokens[0].model = "é".repeat(150);
        let body = rendered(&Copy::default(), &extra, &TelemetryNames::default()).body;
        assert!(body.contains(&"é".repeat(100)));
        assert!(!body.contains(&"é".repeat(101)));
    }

    #[test]
    fn a_sum_does_not_fall_when_an_agent_is_folded() {
        let part = |id: &str| key(AgentKind::Claude, id, id, "local", "repo");
        let written = |keys: [Key; 3]| {
            let mut copy = Copy {
                at: at(30),
                ..Default::default()
            };
            for (key, seconds) in keys.into_iter().zip([0.1, 0.2, 0.3]) {
                copy.time
                    .insert((key.clone(), AgentState::Working), total(seconds));
                copy.waits
                    .insert((key, WaitReason::Question), histogram(12, 0, seconds));
            }
            let body = rendered(&copy, &Extra::default(), &TelemetryNames::default()).body;
            [
                points(&body, "switchyard.agent.time")[0]["asDouble"].clone(),
                points(&body, "switchyard.wait.duration")[0]["sum"].clone(),
            ]
        };
        let before = written([part("a"), part("b"), part("c")]);
        let folded = Key {
            session: None,
            ..part("c")
        };
        // The folded part sorts first, so the parts add up in another order.
        assert_eq!(written([part("a"), part("b"), folded]), before);
        assert_eq!(before, [json!(0.6), json!(0.6)]);
    }

    #[test]
    fn a_model_leaves_without_its_path_or_account() {
        let mut extra = extra();
        let row = extra.tokens.remove(0);
        extra.tokens = [
            "/home/MARKER/x.gguf",
            r"C:\Users\MARKER\x.gguf",
            "arn:aws:bedrock:eu-west-1:123456789012:inference-profile/eu.anthropic.claude",
            "MARKER/\u{7}\n",
        ]
        .map(|model| TokenRow {
            model: model.into(),
            ..row.clone()
        })
        .into();
        let body = rendered(&Copy::default(), &extra, &TelemetryNames::default()).body;
        for mark in ["MARKER", "123456789012", "arn:"] {
            assert!(!body.contains(mark), "{mark}: {body}");
        }
        let cost: Vec<_> = points(&body, "switchyard.cost")
            .iter()
            .map(|p| {
                (
                    attribute(p, "model").unwrap().to_string(),
                    p["asDouble"].clone(),
                )
            })
            .collect();
        // Rows that look alike are added up.
        assert_eq!(
            cost,
            [
                ("eu.anthropic.claude".into(), json!(0.25)),
                ("unknown".into(), json!(0.25)),
                ("x.gguf".into(), json!(0.5)),
            ]
        );
    }

    #[test]
    fn a_switch_turned_on_and_off_makes_no_series_fall() {
        let mut copy = copy(&[]);
        let scratch = Key {
            repository: None,
            ..key(AgentKind::Claude, "id-1", "a", "local", "")
        };
        let repo = key(AgentKind::Claude, "id-2", "b", "local", "repo");
        for (key, seconds) in [(scratch, 10.0), (repo, 90.0)] {
            copy.time.insert((key, AgentState::Working), total(seconds));
        }
        let sent = |repositories| {
            let names = TelemetryNames {
                repositories,
                ..Default::default()
            };
            let body = rendered(&copy, &Extra::default(), &names).body;
            points(&body, "switchyard.agent.time")
                .iter()
                .map(|p| {
                    let repository = attribute(p, "repository").map(|r| r.to_string());
                    (repository, p["asDouble"].clone())
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(sent(false), [(None, json!(100.0))]);
        // An agent without a repository does not go on in the series of all.
        assert_eq!(
            sent(true),
            [
                (Some("none".into()), json!(10.0)),
                (Some("repo".into()), json!(90.0))
            ]
        );
    }

    #[test]
    fn every_combination_of_switches_keeps_series_apart_and_sums_whole() {
        let base = || key(AgentKind::Claude, "id-1", "name-a", "local", "repo-a");
        let keys = [
            base(),
            Key {
                agent: AgentKind::Codex,
                ..base()
            },
            Key {
                host: "box".into(),
                ..base()
            },
            Key {
                repository: Some("repo-b".into()),
                ..base()
            },
            key(AgentKind::Claude, "id-2", "name-b", "local", "repo-a"),
            Key {
                session: None,
                ..base()
            },
        ];
        let mut copy = copy(&[]);
        for (n, key) in keys.iter().enumerate() {
            // Each part has its own bit, so a sum says which parts are in it.
            let bit = 1u64 << n;
            let k = || key.clone();
            let histogram = |bounds| Histogram {
                count: bit,
                ..histogram(bounds, 0, bit as f64)
            };
            copy.agents.insert((k(), AgentState::Working), bit);
            copy.agents.insert((k(), AgentState::Done), 0);
            copy.time
                .insert((k(), AgentState::Working), total(bit as f64));
            copy.waits
                .insert((k(), WaitReason::Question), histogram(12));
            copy.turns.insert((k(), TurnOutcome::Ok), histogram(12));
            copy.turn_tool_calls.insert(k(), histogram(9));
            copy.tool_calls
                .insert((k(), "Bash".into(), false), total(bit));
            copy.subagents.insert((k(), "Explore".into()), total(bit));
            copy.failures.insert((k(), FailureKind::Turn), total(bit));
            copy.limit_stops.insert(k(), total(bit));
        }
        for switches in 0..16 {
            let names = TelemetryNames {
                agents: switches & 1 != 0,
                repositories: switches & 2 != 0,
                hosts: switches & 4 != 0,
                custom_tools: switches & 8 != 0,
            };
            // All six bits, without the removed agent's when agents are named.
            let expected = if names.agents { 31 } else { 63 };
            let body = rendered(&copy, &Extra::default(), &names).body;
            assert_eq!(metrics(&body).len(), 9, "{names:?}");
            for metric in metrics(&body) {
                let name = metric["name"].as_str().unwrap();
                let points = points(&body, name);
                let mut sets: Vec<String> =
                    points.iter().map(|p| p["attributes"].to_string()).collect();
                sets.sort();
                sets.dedup();
                assert_eq!(sets.len(), points.len(), "{name} with {names:?}");
                let number = |v: &Value| match v.as_str() {
                    Some(text) => text.parse::<f64>().unwrap(),
                    None => v.as_f64().unwrap(),
                };
                let fields: &[&str] = if metric.get("histogram").is_some() {
                    &["count", "sum"]
                } else if name == "switchyard.agent.time" {
                    &["asDouble"]
                } else {
                    &["asInt"]
                };
                for field in fields {
                    let sum: f64 = points.iter().map(|p| number(&p[*field])).sum();
                    assert_eq!(sum, f64::from(expected), "{name} {field} with {names:?}");
                }
            }
            let done: Vec<_> = points(&body, "switchyard.agents")
                .into_iter()
                .filter(|p| attribute(p, "state") == Some("done"))
                .collect();
            assert!(!done.is_empty());
            assert!(done.iter().all(|p| p["asInt"] == "0"));
        }
    }

    #[test]
    fn no_mcp_name_is_built_in() {
        for name in builtin::CLAUDE_TOOLS.iter().chain(builtin::CODEX_TOOLS) {
            assert!(!name.starts_with("mcp__"), "{name}");
        }
        for name in builtin::SUBAGENTS {
            assert!(!name.starts_with("mcp__"), "{name}");
        }
        assert!(!builtin::is_tool("mcp__server__tool"));
        assert!(!builtin::is_subagent("mcp__server__agent"));
    }

    #[test]
    fn a_start_after_its_point_is_left_out() {
        let mut copy = copy(&[claude()]);
        copy.at = at(10);
        copy.limit_stops.insert(
            claude(),
            Total {
                since: at(20),
                value: 1,
            },
        );
        for second in [10, 11] {
            copy.at = at(second);
            let body = rendered(&copy, &Extra::default(), &TelemetryNames::default()).body;
            let stops = points(&body, "switchyard.limit.stops");
            // The clock went back: a start made up from the time would move with every send.
            assert!(stops[0].get("startTimeUnixNano").is_none(), "{body}");
        }
    }
}
