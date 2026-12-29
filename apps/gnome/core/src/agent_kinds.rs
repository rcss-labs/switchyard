//! The kinds of agents (docs/api.md, "Agent kinds" and "OpenCode").
//!
//! `switchyard_proto::AgentKind` is a closed list, and a Core may name a kind that is not in it.
//! So the app names a kind by [`Kind`], its wire word, and asks the table what it can do. The
//! shared types are still what reads and writes the answers of Core: where they would fail on a
//! word, the word is set aside first ([`tolerate`], [`settings`], [`repo`]) and put back when it is
//! sent ([`create_params`]). A session carries its word with it, in `earlier_conversations`, which
//! is Core's own field that no app reads and no app sends back.

use crate::viewmodel::ProgramLine;
use serde::de::value::{Error as NoWord, StrDeserializer};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Mutex;
use switchyard_proto::kinds::{self, KindOnWire};
use switchyard_proto::{
    AgentKind, CreateSession, EngineTab, ProgramSource, RepoConfig, Session, Settings, LOCAL_HOST,
};

/// A kind of agent by its word on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Kind(&'static str);

/// The words and names Core has said, each kept once for the life of the app.
fn kept(text: &str) -> &'static str {
    static TEXTS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut texts = TEXTS.lock().unwrap();
    if let Some(known) = texts.iter().find(|t| **t == text) {
        return known;
    }
    let new: &'static str = Box::leak(text.to_owned().into_boxed_str());
    texts.push(new);
    new
}

/// What Core's table said, by wire word. A fact about a kind, so it is one for the whole app.
static LEARNED: Mutex<Vec<KindOnWire>> = Mutex::new(Vec::new());

impl Kind {
    pub const CLAUDE: Kind = Kind("claude");
    pub const CODEX: Kind = Kind("codex");
    pub const OPENCODE: Kind = Kind("opencode");

    pub fn from_word(word: &str) -> Kind {
        Kind(kept(word))
    }

    pub fn word(self) -> &'static str {
        self.0
    }

    /// The same kind in the shared types; None when they do not list it.
    pub fn shared(self) -> Option<AgentKind> {
        shared(self.0)
    }
}

pub(crate) fn shared(word: &str) -> Option<AgentKind> {
    AgentKind::deserialize(StrDeserializer::<NoWord>::new(word)).ok()
}

impl From<AgentKind> for Kind {
    fn from(kind: AgentKind) -> Kind {
        let word = serde_json::to_value(kind).unwrap_or_default();
        Kind::from_word(word.as_str().unwrap_or_default())
    }
}

impl Serialize for Kind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for Kind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Kind::from_word(&String::deserialize(deserializer)?))
    }
}

/// Takes what `agents.kinds` said.
pub fn learn(rows: &[KindOnWire]) {
    let mut learned = LEARNED.lock().unwrap();
    for row in rows {
        learned.retain(|r| r.wire != row.wire);
        learned.push(row.clone());
    }
}

/// The row of a kind: Core's, or the one this app was built with.
pub fn row(kind: Kind) -> Option<KindOnWire> {
    let learned = LEARNED.lock().unwrap();
    let found = learned.iter().find(|r| r.wire == kind.0).cloned();
    found.or_else(|| kinds::by_wire(kind.0).map(KindOnWire::from))
}

/// What agents of a kind do without asking by default, for the owner. An older Core's row has
/// none, so the built-in sentence stands in for it.
pub fn asks_less(kind: Kind) -> Option<String> {
    row(kind).and_then(|r| r.asks_less).or_else(|| {
        kinds::by_wire(kind.0)
            .and_then(|r| r.asks_less)
            .map(str::to_string)
    })
}

/// The name the owner reads; the word for a kind nothing is known of.
pub fn name(kind: Kind) -> &'static str {
    row(kind).map_or(kind.0, |r| kept(&r.name))
}

/// Whether the kind has an ability. One that nothing is known of has none.
pub fn can(kind: Kind, ability: &str) -> bool {
    row(kind).is_some_and(|r| r.abilities.get(ability) == Some(&Value::Bool(true)))
}

/// How an answer reaches the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answers {
    Hook,
    Api,
    Keys,
    /// A way this app does not know: nothing is offered for it.
    Unknown,
}

pub fn answers(kind: Kind) -> Answers {
    let word = row(kind).and_then(|r| r.abilities.get("answers").cloned());
    match word.as_ref().and_then(Value::as_str) {
        Some("hook") => Answers::Hook,
        Some("api") => Answers::Api,
        Some("keys") => Answers::Keys,
        _ => Answers::Unknown,
    }
}

/// The kinds of a Core without `agent_opencode`.
pub fn built_in() -> Vec<Kind> {
    vec![Kind::CLAUDE, Kind::CODEX]
}

/// The kinds a form offers, in the order of Core's table.
pub fn offered(state: &crate::state::AppState) -> Vec<Kind> {
    match state.agent_kinds.is_empty() {
        true => built_in(),
        false => state.agent_kinds.clone(),
    }
}

// ----- what a form says -----

/// Under the form when the kind cannot do all that the others can.
pub fn start_notes(kind: Kind) -> Vec<String> {
    let Some(row) = row(kind) else {
        return vec![];
    };
    let mut notes = vec![];
    if kind == Kind::OPENCODE {
        notes.push(format!("{} uses its own default model.", row.name));
    }
    let missing: Vec<&str> = ["limits", "search", "steps"]
        .into_iter()
        .filter(|ability| row.abilities.get(*ability) != Some(&Value::Bool(true)))
        .collect();
    if !missing.is_empty() {
        notes.push(format!("Not yet for {}: {}.", row.name, missing.join(", ")));
    }
    notes
}

/// Said once, at the first OpenCode agent.
pub const ASKS_LESS: &str = "OpenCode runs commands and edits files without asking, unless your OpenCode configuration says otherwise.";

/// Whether a first message of this kind takes pictures. No ability of the table says it
/// (docs/api.md, "OpenCode", "Missing at first").
pub fn takes_pictures(kind: Kind) -> bool {
    kind != Kind::OPENCODE
}

/// Why a picture does not go, as a static text for the list of files.
pub fn no_pictures(name: &str) -> &'static str {
    kept(&format!("Pictures are not passed to {name}"))
}

// ----- sessions -----

const MARK: &str = "agent-kind:";

/// The kind of a session, also one the shared types cannot name.
pub fn kind_of(session: &Session) -> Kind {
    marked_kind(&session.earlier_conversations, session.agent)
}

/// The kind of an engine tab, also one the shared types cannot name.
pub fn tab_kind(tab: &EngineTab) -> Kind {
    marked_kind(&tab.earlier_conversations, tab.agent)
}

/// The word that a placeholder was marked with, else the shared kind.
fn marked_kind(earlier_conversations: &[String], agent: AgentKind) -> Kind {
    match earlier_conversations
        .iter()
        .filter_map(|c| c.strip_prefix(MARK))
        .next()
    {
        Some(word) => Kind::from_word(word),
        None => agent.into(),
    }
}

/// Makes every session in an answer or event of Core readable by the shared types.
pub fn tolerate(value: &mut Value) {
    match value {
        Value::Object(map) => {
            tolerate_switch(map);
            let word = match map.get("agent") {
                Some(Value::String(word)) if map.contains_key("tmux_target") => word,
                _ => return map.values_mut().for_each(tolerate),
            };
            if shared(word).is_none() {
                let word = word.clone();
                mark_unknown(map, &word);
            }
            // The limit of a session is of its own kind: the same placeholder, as for the session.
            if let Some(Value::Object(stop)) = map.get_mut("limit_stop") {
                let unknown = stop
                    .get("agent")
                    .and_then(Value::as_str)
                    .is_some_and(|word| shared(word).is_none());
                if unknown {
                    stop.insert("agent".into(), json!(AgentKind::Claude));
                }
            }
            map.values_mut().for_each(tolerate);
        }
        Value::Array(list) => list.iter_mut().for_each(tolerate),
        _ => {}
    }
}

/// Puts the word of a kind the shared types do not list into the object as a placeholder: the
/// shared kind of `agent`, with the word kept in `earlier_conversations`.
fn mark_unknown(map: &mut serde_json::Map<String, Value>, word: &str) {
    let mark = json!(format!("{MARK}{word}"));
    let list = map
        .entry("earlier_conversations")
        .or_insert_with(|| json!([]));
    if let Some(list) = list.as_array_mut() {
        list.push(mark);
    }
    map.insert("agent".into(), json!(AgentKind::Claude));
}

/// The engines, the switch and the limit order (docs/api.md, "Switching the engine") as the shared
/// types read them. An engine tab of a kind they do not list keeps its word, as a session does. A
/// switch to such a kind is left out, and such a kind is left out of the order of the limit switch.
fn tolerate_switch(map: &mut serde_json::Map<String, Value>) {
    if let Some(Value::Array(tabs)) = map.get_mut("engines") {
        for tab in tabs.iter_mut() {
            if let Some(tab) = tab.as_object_mut() {
                let word = tab.get("agent").and_then(Value::as_str).map(str::to_string);
                if let Some(word) = word.filter(|word| shared(word).is_none()) {
                    mark_unknown(tab, &word);
                }
            }
        }
    }
    let switch_to_unknown = map
        .get("switching")
        .and_then(|switching| switching.get("to"))
        .and_then(Value::as_str)
        .is_some_and(|word| shared(word).is_none());
    if switch_to_unknown {
        map.remove("switching");
    }
    if let Some(Value::Object(on_limit)) = map.get_mut("on_limit") {
        if let Some(Value::Array(order)) = on_limit.get_mut("order") {
            order.retain(|choice| {
                choice
                    .get("agent")
                    .and_then(Value::as_str)
                    .is_none_or(|word| shared(word).is_some())
            });
        }
    }
}

/// What `sessions.create` is sent: the request, with the word of its kind.
pub fn create_params(request: &CreateSession, kind: Kind) -> Value {
    let mut params = serde_json::to_value(request).unwrap_or_default();
    params["agent"] = json!(kind);
    params
}

// ----- default agents -----

/// The default agents that the shared types cannot name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Defaults {
    pub settings: Option<Kind>,
    /// By the path of the repository.
    pub repos: BTreeMap<String, Kind>,
}

impl Defaults {
    pub fn of_settings(&self, settings: &Settings) -> Kind {
        self.settings
            .unwrap_or_else(|| settings.default_agent.into())
    }

    pub fn of_repo(&self, repo: &RepoConfig) -> Kind {
        let unnamed = self.repos.get(&repo.path);
        unnamed
            .copied()
            .unwrap_or_else(|| repo.default_agent.into())
    }

    /// Keeps a repository as Core sent it.
    pub fn take_repo(&mut self, value: Value) -> Result<RepoConfig, serde_json::Error> {
        let (repo, word) = repo(value)?;
        match word {
            Some(word) => self.repos.insert(repo.path.clone(), word),
            None => self.repos.remove(&repo.path),
        };
        Ok(repo)
    }
}

fn set_aside(value: &mut Value) -> Option<Kind> {
    let word = value.get("default_agent")?.as_str()?;
    if shared(word).is_some() {
        return None;
    }
    let kind = Kind::from_word(word);
    value["default_agent"] = json!(AgentKind::Claude);
    Some(kind)
}

pub fn settings(mut value: Value) -> Result<(Settings, Option<Kind>), serde_json::Error> {
    let kind = set_aside(&mut value);
    Ok((serde_json::from_value(value)?, kind))
}

pub fn repo(mut value: Value) -> Result<(RepoConfig, Option<Kind>), serde_json::Error> {
    let kind = set_aside(&mut value);
    Ok((serde_json::from_value(value)?, kind))
}

// ----- programs and checks -----

/// One entry of `agents.programs`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ProgramRow {
    pub agent: Kind,
    pub source: ProgramSource,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub problem: Option<String>,
}

impl From<switchyard_proto::AgentProgram> for ProgramRow {
    fn from(p: switchyard_proto::AgentProgram) -> ProgramRow {
        ProgramRow {
            agent: p.agent.into(),
            source: p.source,
            path: p.path,
            problem: p.problem,
        }
    }
}

/// One row of `hosts.check`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CliRow {
    pub agent: Kind,
    #[serde(default)]
    pub found: bool,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub logged_in: Option<bool>,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub providers: Option<Vec<String>>,
    #[serde(default)]
    pub too_old: Option<bool>,
}

/// The answer of `hosts.check`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct HostRows {
    pub host: String,
    #[serde(default)]
    pub connected: bool,
    #[serde(default, deserialize_with = "rows")]
    pub clis: Vec<CliRow>,
}

/// The answer of `agents.kinds`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Table {
    #[serde(deserialize_with = "rows")]
    pub kinds: Vec<KindOnWire>,
}

pub fn check_row(rows: Option<&[CliRow]>, kind: Kind) -> Option<&CliRow> {
    rows?.iter().find(|r| r.agent == kind)
}

fn providers_line(names: &[String]) -> String {
    match names {
        [] => "No stored login. Providers in your OpenCode configuration are not listed.".into(),
        [one] => format!("1 provider connected: {one}"),
        many => format!("{} providers connected: {}", many.len(), many.join(", ")),
    }
}

/// What a check says about one kind. None: nothing to add to what is there already.
/// `row` is None for a kind the answer did not have, which an older Runner leaves out.
pub fn check_line(kind: Kind, row: Option<&CliRow>) -> Option<ProgramLine> {
    let name = name(kind);
    let Some(row) = row else {
        return Some(ProgramLine::Problem(format!(
            "Update Switchyard on this computer to use {name}."
        )));
    };
    if row.too_old == Some(true) {
        // Only OpenCode is ever too old today; another kind says why itself.
        return Some(ProgramLine::Problem(match &row.problem {
            _ if kind == Kind::OPENCODE => {
                "This is OpenCode 1. Switchyard needs OpenCode 2.".into()
            }
            Some(problem) => problem.clone(),
            None => format!("This {name} is too old."),
        }));
    }
    if let Some(problem) = row.problem.as_ref().filter(|p| !p.trim().is_empty()) {
        return Some(ProgramLine::Problem(problem.clone()));
    }
    if !row.found {
        return Some(ProgramLine::Problem("Not found.".into()));
    }
    let mut parts = vec![];
    if let Some(version) = &row.version {
        parts.push(format!("Version {version}"));
    }
    if let Some(providers) = &row.providers {
        parts.push(providers_line(providers));
    }
    (!parts.is_empty()).then(|| ProgramLine::Fine(parts.join(" \u{b7} ")))
}

/// What `hosts.check` of this computer is asked with.
pub fn check_local() -> Value {
    json!({"name": LOCAL_HOST})
}

fn rows<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<Vec<T>, D::Error> {
    Ok(Rows::deserialize(from)?.0)
}

/// A list of Core's, read row by row: a row that cannot be read is left out, the others stay.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rows<T>(pub Vec<T>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Rows<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let rows = Vec::<Value>::deserialize(deserializer)?;
        Ok(Rows(
            rows.into_iter()
                .filter_map(|row| T::deserialize(row).ok())
                .collect(),
        ))
    }
}
