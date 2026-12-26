//! What each kind of agent is called and what it can do (docs/api.md, "Agent kinds" and
//! "OpenCode").

use crate::model::AgentKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// How the owner's answer to a permission request reaches the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Answers {
    /// The agent's hook waits and prints it.
    Hook,
    /// It is posted to the agent's server.
    Api,
    /// Keys are typed into the agent's dialog.
    Keys,
}

/// How Switchyard's own words reach the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Instructions {
    SystemPrompt,
    Config,
    /// At the head of the first message.
    FirstMessage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Abilities {
    pub answers: Answers,
    pub steps: bool,
    pub limits: bool,
    pub search: bool,
    /// The files the agent only read are known too.
    pub reads_known: bool,
    pub remote_control: bool,
    pub short_questions: bool,
    pub skills: bool,
    pub instructions: Instructions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindInfo {
    /// The word of `AgentKind` on the wire.
    pub wire: &'static str,
    /// The name the owner reads.
    pub name: &'static str,
    pub program: &'static str,
    pub rules_file: &'static str,
    /// The tool's own folder, from the home of the computer.
    pub home: &'static str,
    pub abilities: Abilities,
    /// A sentence for the owner when agents of this kind act without asking by default.
    pub asks_less: Option<&'static str>,
}

/// Every kind there is a row for, also one `AgentKind` does not name yet.
pub const TABLE: &[KindInfo] = &[
    KindInfo {
        wire: "claude",
        name: "Claude Code",
        program: "claude",
        rules_file: "CLAUDE.md",
        home: "~/.claude",
        abilities: Abilities {
            answers: Answers::Hook,
            steps: true,
            limits: true,
            search: true,
            reads_known: true,
            remote_control: true,
            short_questions: true,
            skills: true,
            instructions: Instructions::SystemPrompt,
        },
        asks_less: None,
    },
    KindInfo {
        wire: "codex",
        name: "Codex",
        program: "codex",
        rules_file: "AGENTS.md",
        home: "~/.codex",
        abilities: Abilities {
            answers: Answers::Keys,
            steps: true,
            limits: true,
            search: true,
            reads_known: false,
            remote_control: false,
            short_questions: true,
            skills: true,
            instructions: Instructions::Config,
        },
        asks_less: None,
    },
    KindInfo {
        wire: "opencode",
        name: "OpenCode",
        program: "opencode",
        rules_file: "AGENTS.md",
        home: "~/.config/opencode",
        abilities: Abilities {
            answers: Answers::Api,
            steps: false,
            limits: false,
            search: false,
            reads_known: false,
            remote_control: false,
            short_questions: false,
            skills: false,
            instructions: Instructions::FirstMessage,
        },
        asks_less: Some(
            "OpenCode runs commands and edits files without asking, unless your OpenCode \
             configuration says otherwise.",
        ),
    },
];

/// The row of a kind.
pub fn of(kind: AgentKind) -> &'static KindInfo {
    match kind {
        AgentKind::Claude => &TABLE[0],
        AgentKind::Codex => &TABLE[1],
        AgentKind::Opencode => &TABLE[2],
    }
}

/// The row with this wire word, also of a kind that cannot be started yet.
pub fn by_wire(wire: &str) -> Option<&'static KindInfo> {
    TABLE.iter().find(|row| row.wire == wire)
}

/// The rows of the kinds this version has.
pub fn built() -> impl Iterator<Item = &'static KindInfo> {
    AgentKind::ALL.iter().map(|&kind| of(kind))
}

/// The answer of `agents.kinds`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentKinds {
    pub kinds: Vec<KindOnWire>,
}

/// A `KindInfo` as a client reads it: an ability, or a word of one, that it does not know is kept.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KindOnWire {
    pub wire: String,
    pub name: String,
    pub program: String,
    pub rules_file: String,
    pub home: String,
    /// Words and booleans by the names of `Abilities`.
    pub abilities: BTreeMap<String, Value>,
    /// Shown on the page of every agent of this kind, as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks_less: Option<String>,
}

impl From<&KindInfo> for KindOnWire {
    fn from(row: &KindInfo) -> Self {
        let abilities = serde_json::to_value(row.abilities)
            .and_then(serde_json::from_value)
            .expect("abilities are an object of words and booleans");
        Self {
            wire: row.wire.into(),
            name: row.name.into(),
            program: row.program.into(),
            rules_file: row.rules_file.into(),
            home: row.home.into(),
            abilities,
            asks_less: row.asks_less.map(Into::into),
        }
    }
}

/// The event of `hook.event` whose payload is `UsageTotals`.
pub const EVENT_USAGE: &str = "Usage";

/// What one conversation has used of one model, from its start. Totals, so that a report that is
/// lost or sent twice does no harm.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageTotals {
    pub conversation_id: String,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// As the agent counts it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AgentKind;

    #[test]
    fn every_kind_of_the_enum_has_a_row() {
        for &kind in AgentKind::ALL {
            assert_eq!(serde_json::to_value(kind).unwrap(), of(kind).wire);
        }
        for row in TABLE {
            assert_eq!(by_wire(row.wire), Some(row));
        }
        assert_eq!(by_wire("aider"), None);
    }

    #[test]
    fn built_kinds_are_those_of_the_enum() {
        let built: Vec<&str> = built().map(|row| row.wire).collect();
        let named: Vec<serde_json::Value> = AgentKind::ALL
            .iter()
            .map(|&kind| serde_json::to_value(kind).unwrap())
            .collect();
        assert_eq!(built.len(), named.len());
        assert!(built.iter().zip(&named).all(|(wire, name)| name == wire));
    }
}
