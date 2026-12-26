//! What the fake Core does for the kinds of agents (docs/api.md, "Agent kinds" and "OpenCode").
//! The shared types cannot name a kind they do not list, so the fake keeps the words beside its
//! data and puts them into what it sends.

use serde_json::{json, Value};
use std::collections::HashMap;
use switchyard_proto::kinds::{AgentKinds, KindOnWire};
use switchyard_proto::AgentKind;

const FIXTURE: &str = include_str!("../../../../../crates/proto/tests/fixtures/agent_kinds.json");

#[derive(Default)]
pub struct FakeKinds {
    /// Core has `agent_opencode`: `agents.kinds` is served.
    pub on: bool,
    /// Kinds after the three of the contract, for a Core newer than the app.
    pub extra: Vec<KindOnWire>,
    /// Rows of `agents.kinds` as written, also ones the app cannot read.
    pub raw: Vec<Value>,
    /// The `agent` of these sessions, by their id.
    pub words: HashMap<String, String>,
    /// `default_agent` of the settings, when it is a kind the shared types do not list.
    pub default_agent: Option<String>,
    /// Entries of `agents.programs` after the two the shared types can say.
    pub programs: Vec<Value>,
    /// What `hosts.check` answers, by the name of the host: its rows.
    pub checks: HashMap<String, Vec<Value>>,
}

impl FakeKinds {
    pub fn kinds(&self) -> AgentKinds {
        let mut kinds: AgentKinds = serde_json::from_str(FIXTURE).expect("the fixture reads");
        kinds.kinds.extend(self.extra.iter().cloned());
        kinds
    }

    /// Puts the words of the sessions into an answer or an event.
    pub(super) fn say(&self, value: &mut Value) {
        match value {
            Value::Object(map) => {
                let word = map.contains_key("tmux_target").then(|| {
                    let id = map.get("id").and_then(Value::as_str)?;
                    self.words.get(id)
                });
                if let Some(Some(word)) = word {
                    map.insert("agent".into(), json!(word));
                    if let Some(stop) = map.get_mut("limit_stop").filter(|s| s.is_object()) {
                        stop["agent"] = json!(word);
                    }
                }
                map.values_mut().for_each(|v| self.say(v));
            }
            Value::Array(list) => list.iter_mut().for_each(|v| self.say(v)),
            _ => {}
        }
    }
}

/// A word of `key` that the shared types do not list is taken out and returned; "claude" stands in.
pub(super) fn set_aside(value: &mut Value, key: &str) -> Option<String> {
    let word = value.get(key)?.as_str()?.to_string();
    if serde_json::from_value::<AgentKind>(json!(word)).is_ok() {
        return None;
    }
    value[key] = json!("claude");
    Some(word)
}

/// A row of `hosts.check` for a program that was found.
pub fn found(agent: &str, path: &str, version: &str) -> Value {
    json!({"agent": agent, "found": true, "path": path, "version": version, "logged_in": null})
}

/// The third kind as a Core with OpenCode has it: its program and what the check of this
/// computer says about it.
pub fn enable_kinds(data: &mut super::FakeData) {
    data.kinds.on = true;
    data.kinds.programs = vec![json!({
        "agent": "opencode", "source": "found",
        "path": "/home/dev/.local/bin/opencode", "problem": null
    })];
    let mut open = found("opencode", "/home/dev/.local/bin/opencode", "2.6.7");
    open["providers"] = json!(["anthropic", "openrouter"]);
    let rows = vec![
        found("claude", "/home/dev/.local/bin/claude", "2.1.0"),
        found("codex", "/usr/local/bin/codex", "0.50.0"),
        open,
    ];
    data.kinds.checks.insert("local".into(), rows);
}
