//! The fake Core's timeline, tunnels and log reader: the fixtures of the contract, and a log of ten
//! million lines that is made up line by line.

use super::fake_core::FakeData;
use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;
use switchyard_proto::{error_code, method, Event};

const TIMELINE: &str = include_str!("../../../../../crates/core/tests/fixtures/timeline.json");
const TUNNELS: &str = include_str!("../../../../../crates/core/tests/fixtures/tunnels.json");

/// The made-up log's first second.
const START: &str = "2026-12-23T00:00:00Z";
/// Every one of these lines is an error.
const ERRORS: u64 = 100;
const LINE_BYTES: u64 = 80;

#[derive(Debug, Clone)]
pub struct FakeFilter {
    pub filter_id: String,
    /// Every how many lines matches; 0: none.
    pub every: u64,
}

pub struct FakeTools {
    /// `timeline.get` answers this, moved so that it ends when it was asked to.
    pub timeline: Value,
    pub tunnels: Value,
    /// How many lines a log that is opened has.
    pub lines: u64,
    /// The open logs' generation; a test raises it when "the file is replaced". 0: not said.
    pub generation: u64,
    /// The open logs, by id, with their path.
    pub logs: HashMap<String, String>,
    pub filters: HashMap<String, FakeFilter>,
    /// The first and the last line number of every part that was given.
    pub given: Vec<[u64; 2]>,
    opened: u64,
}

/// Turns the capabilities on, with invented agents, tunnels and a log.
pub fn sample_tools(data: &mut FakeData) {
    data.tools = Some(FakeTools {
        timeline: serde_json::from_str(TIMELINE).expect("the fixture"),
        tunnels: serde_json::from_str(TUNNELS).expect("the fixture"),
        lines: 10_000_000,
        generation: 1,
        logs: HashMap::new(),
        filters: HashMap::new(),
        given: vec![],
        opened: 0,
    });
}

fn start() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(START).unwrap().to_utc()
}

fn line(n: u64) -> Value {
    let at = start() + Duration::milliseconds(n as i64 * 10);
    let (level, word, what) = if n % ERRORS == 0 {
        (
            "error",
            "ERROR",
            format!("request {n} failed: upstream timed out"),
        )
    } else if n % 37 == 0 {
        ("warning", "WARN", format!("request {n} is slow"))
    } else {
        ("info", "INFO", format!("request {n} served"))
    };
    let clock = at.format("%Y-%m-%d %H:%M:%S");
    match n % ERRORS {
        1 if n > 1 => {
            json!({"n": n, "text": "    at handler (server.js:12)", "level": "other", "more": true})
        }
        _ if n == 1 => json!({"n": n, "at": at, "level": "info",
            "text": format!("{clock} INFO <b>start</b> \\x1b \u{5e9}\u{5dc}\u{5d5}\u{5dd}")}),
        2 => json!({"n": n, "at": at, "level": level, "text": "request served",
            "fields": {"msg": "request served", "status": 200, "level": "info"}}),
        3 => json!({"n": n, "at": at, "level": level, "cut": 1_258_291,
            "text": format!("{clock} {word} payload: {}", "a".repeat(3000))}),
        _ => json!({"n": n, "at": at, "level": level, "text": format!("{clock} {word} {what}")}),
    }
}

fn file(tools: &FakeTools, id: &str) -> Value {
    let lines = tools.lines;
    let end = start() + Duration::milliseconds(lines as i64 * 10);
    let seconds = (lines / 100 / 48).max(1);
    let counts: Vec<[u64; 3]> = (0..48)
        .map(|i| {
            let all = lines / 48;
            let errors = if (20..24).contains(&i) {
                all / 10
            } else {
                all / 100
            };
            [all, errors, all / 37]
        })
        .collect();
    json!({"id": id, "path": tools.logs[id], "generation": tools.generation, "bytes": lines * LINE_BYTES,
        "read_bytes": lines * LINE_BYTES, "state": "ready", "lines": lines,
        "from": start(), "to": end, "format": {"time": "iso", "level": "word"},
        "buckets": {"start": start(), "seconds": seconds, "counts": counts}})
}

fn filter(tools: &FakeTools, filter: &FakeFilter) -> Value {
    let matches = tools
        .lines
        .checked_div(filter.every)
        .unwrap_or(0)
        .min(1_000_000);
    json!({"filter_id": filter.filter_id, "state": "ready", "matches": matches,
        "generation": tools.generation,
        "matched_bytes": matches * LINE_BYTES, "searched_bytes": tools.lines * LINE_BYTES})
}

fn number(params: &Value, name: &str) -> u64 {
    params[name].as_u64().unwrap_or_default()
}

fn text<'a>(params: &'a Value, name: &str) -> &'a str {
    params[name].as_str().unwrap_or_default()
}

type Outcome = Result<Value, (i64, String)>;

fn no(code: i64, why: &str) -> Outcome {
    Err((code, why.into()))
}

/// `None`: not a method of these.
pub(super) fn answer(
    data: &mut FakeData,
    name: &str,
    params: &Value,
    events: &mut Vec<Event>,
) -> Option<Outcome> {
    if !["timeline.", "tunnels.", "logs."]
        .iter()
        .any(|p| name.starts_with(p))
    {
        return None;
    }
    let Some(tools) = data.tools.as_mut() else {
        return Some(no(error_code::METHOD_NOT_FOUND, "method not found"));
    };
    Some(match name {
        method::TIMELINE_GET => timeline(tools, params),
        method::TUNNELS_LIST => Ok(tools.tunnels.clone()),
        method::TUNNELS_OPEN if params["host"] == "nowhere" => {
            no(error_code::NOT_FOUND, "no such host: nowhere")
        }
        method::TUNNELS_OPEN | method::TUNNELS_CLOSE | method::TUNNELS_FORGET => {
            tunnels(tools, name, params);
            events.push(Event::TunnelsChanged {});
            Ok(tools.tunnels.clone())
        }
        method::LOGS_OPEN => {
            tools.opened += 1;
            let id = format!("l{}", tools.opened);
            tools.logs.insert(id.clone(), text(params, "path").into());
            Ok(file(tools, &id))
        }
        method::LOGS_CLOSE => {
            tools.logs.remove(text(params, "id"));
            Ok(json!({}))
        }
        _ if !tools.logs.contains_key(text(params, "id")) => {
            no(error_code::NOT_FOUND, "no such log")
        }
        // Numbers of another generation are refused, and nothing is given.
        method::LOGS_LINES | method::LOGS_GIVE
            if params["generation"]
                .as_u64()
                .is_some_and(|g| g != tools.generation) =>
        {
            no(error_code::LOG_REPLACED, "the file was replaced")
        }
        method::LOGS_GET => {
            let id = text(params, "id");
            let mut now = json!({"file": file(tools, id)});
            let kept = tools.filters.get(id);
            if let Some(kept) = kept.filter(|f| f.filter_id == text(params, "filter_id")) {
                now["filter"] = filter(tools, kept);
            }
            Ok(now)
        }
        method::LOGS_FILTER => {
            let id = text(params, "id").to_string();
            // Nothing set: no filter, and the search ends.
            if params.as_object().is_some_and(|p| p.len() == 1) {
                tools.filters.remove(&id);
                return Some(Ok(json!({"filter_id": "", "state": "ready", "matches": 0,
                    "searched_bytes": 0})));
            }
            let words = text(params, "words").to_lowercase();
            if text(params, "pattern").starts_with('*') {
                return Some(no(error_code::INVALID_PARAMS, "regex parse error"));
            }
            let errors = params["levels"] == json!(["error"]) || words.contains("error");
            let every = if errors {
                ERRORS
            } else if words.is_empty() || words.contains("request") {
                1
            } else {
                0
            };
            tools.opened += 1;
            let made = FakeFilter {
                filter_id: format!("f{}", tools.opened),
                every,
            };
            let answer = filter(tools, &made);
            tools.filters.insert(id, made);
            Ok(answer)
        }
        method::LOGS_LINES => {
            let every = tools
                .filters
                .get(text(params, "id"))
                .filter(|f| f.filter_id == text(params, "filter_id"))
                .map_or(1, |f| f.every);
            let total = tools.lines.checked_div(every).unwrap_or(0);
            let from = number(params, "from_line").max(1);
            let count = number(params, "count").min(500);
            let lines: Vec<Value> = (from..from.saturating_add(count))
                .take_while(|place| *place <= total)
                .map(|place| line(place * every))
                .collect();
            Ok(json!({"lines": lines, "first": from, "total": total,
                "generation": tools.generation}))
        }
        method::LOGS_AT => {
            let time = text(params, "time").parse::<DateTime<Utc>>().ok();
            let n = time.map_or(1, |t| ((t - start()).num_milliseconds() / 10).max(1) as u64);
            Ok(json!({"line": n.min(tools.lines)}))
        }
        method::LOGS_GIVE => {
            let from = number(params, "from_line");
            // With `filter_id` the numbers count matches, as Core counts them.
            let every = tools
                .filters
                .get(text(params, "id"))
                .filter(|f| f.filter_id == text(params, "filter_id"))
                .map(|f| f.every.max(1));
            let lines = match from {
                0 => tools.lines / every.unwrap_or(1),
                from => {
                    let to = number(params, "to_line");
                    let every = every.unwrap_or(1);
                    tools.given.push([from * every, to * every]);
                    to.saturating_sub(from) + 1
                }
            };
            let bytes = (lines * LINE_BYTES).min(25_000_000);
            let path = "/home/sam/api/.switchyard/attachments/lines.log";
            Ok(
                json!({"file": {"name": "lines.log", "path": path, "bytes": bytes, "kind": "file"},
                "cut": lines * LINE_BYTES > 25_000_000,
                "type": [{"paste": path}]}),
            )
        }
        _ => no(error_code::METHOD_NOT_FOUND, "method not found"),
    })
}

/// The fixture's span, put so that it ends where the asked one does.
fn timeline(tools: &FakeTools, params: &Value) -> Outcome {
    let parse = |v: &Value| v.as_str().and_then(|t| t.parse::<DateTime<Utc>>().ok());
    let (Some(from), Some(to)) = (parse(&params["from"]), parse(&params["to"])) else {
        return no(error_code::INVALID_PARAMS, "from and to");
    };
    if from > to || to - from > Duration::days(31) {
        return no(error_code::INVALID_PARAMS, "the span");
    }
    let shift = to - parse(&tools.timeline["to"]).unwrap_or(to);
    fn moved(value: &mut Value, shift: Duration) {
        match value {
            Value::String(text) => {
                if let Ok(at) = text.parse::<DateTime<Utc>>() {
                    *text = (at + shift).to_rfc3339();
                }
            }
            Value::Array(list) => list.iter_mut().for_each(|v| moved(v, shift)),
            Value::Object(map) => map.values_mut().for_each(|v| moved(v, shift)),
            _ => {}
        }
    }
    let mut timeline = tools.timeline.clone();
    moved(&mut timeline, shift);
    timeline["from"] = json!(from);
    timeline["to"] = json!(to);
    Ok(timeline)
}

fn tunnels(tools: &mut FakeTools, name: &str, params: &Value) {
    let id = text(params, "id").to_string();
    tools.opened += 1;
    let (new_id, lists) = (format!("n{}", tools.opened), &mut tools.tunnels);
    match name {
        method::TUNNELS_OPEN => {
            let port = number(params, "target_port");
            let local = params["local_port"].as_u64().unwrap_or(port);
            let target = params["target_host"].as_str().unwrap_or("127.0.0.1");
            let mut tunnel = json!({"id": new_id, "host": params["host"], "target_host": target,
                "target_port": port, "local_port": local, "state": "connecting"});
            if params["name"].is_string() {
                tunnel["name"] = params["name"].clone();
            }
            let open = lists["open"].as_array_mut().unwrap();
            // A target that is open already gives no new row.
            let there = ["host", "target_host", "target_port"];
            if !open.iter().any(|t| there.iter().all(|k| t[k] == tunnel[k])) {
                open.push(tunnel);
            }
        }
        method::TUNNELS_CLOSE => {
            let open = lists["open"].as_array_mut().unwrap();
            if let Some(at) = open.iter().position(|t| t["id"] == id) {
                let mut tunnel = open.remove(at);
                tunnel["state"] = json!("closed");
                lists["earlier"].as_array_mut().unwrap().insert(0, tunnel);
            }
        }
        _ => {
            let earlier = lists["earlier"].as_array_mut().unwrap();
            earlier.retain(|t| t["id"] != id);
        }
    }
}
