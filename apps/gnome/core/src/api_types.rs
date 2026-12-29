//! Result shapes from docs/api.md that `crates/proto` does not define yet.

use crate::agent_kinds::Kind;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use switchyard_proto::{AgentKind, Session, SessionState, UsageEntry, WorkspaceKind};

/// Connectors whose tokens Core stores (`connectors.set_token`).
pub const CONNECTOR_NAMES: &[&str] = &["jira", "github", "slack", "onepassword"];

pub fn connector_label(name: &str) -> &'static str {
    match name {
        "jira" => "Jira API token",
        "github" => "GitHub token",
        "slack" => "Slack token",
        "onepassword" => "1Password service account token",
        _ => "Connector token",
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AttachCommand {
    pub argv: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DiffResult {
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub patch: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MarkdownResult {
    #[serde(default)]
    pub markdown: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FinishResult {
    pub session: Session,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// A credential Switchyard gives to every agent: where its value lives and the name agents see it by.
/// Never the value. `kind` is text, so a store this app does not know is still listed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Credential {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub reference: String,
    #[serde(default = "default_ttl")]
    pub ttl_seconds: u32,
    #[serde(default)]
    pub env_var: Option<String>,
    #[serde(default)]
    pub aws_source_profile: Option<String>,
    #[serde(default)]
    pub aws_region: Option<String>,
}

fn default_ttl() -> u32 {
    900
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct RefreshResult {
    #[serde(default)]
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ExportResult {
    pub path: String,
}

// ----- Usage history and tool files, decoded leniently -----
//
// `crates/proto` reads these answers strictly, so one value a newer Core adds (a new agent tool, session
// state or kind of file) would fail the whole screen. These copies keep the same JSON and turn what is
// unknown into "unknown", the way the Mac and KDE apps do.

/// A value that is null, missing or not one of the known ones reads as None.
fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|v| serde_json::from_value(v).ok()))
}

/// An entry of an engine that the shared types do not list counts for the agent's engine.
fn entries<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<UsageEntry>, D::Error> {
    let mut entries = Vec::<serde_json::Value>::deserialize(deserializer)?;
    for entry in entries.iter_mut().filter_map(|e| e.as_object_mut()) {
        let agent = entry.get("agent");
        if agent.is_some_and(|a| AgentKind::deserialize(a).is_err()) {
            entry.remove("agent");
        }
    }
    serde_json::from_value(entries.into()).map_err(serde::de::Error::custom)
}

/// `switchyard_proto::Template` with the kind as its word, so that a template of a kind the shared
/// types do not list is shown, edited and saved as it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Template {
    /// Empty when it is saved for the first time: Core then gives it one.
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// The colour of its icon, one of the project colours; `grey` when empty.
    #[serde(default)]
    pub color: String,
    /// Absent: the default agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<Kind>,
    /// Absent: this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub workspace: WorkspaceKind,
    /// The repository of a worktree, or the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    /// Name of the new branch, with blanks: "fix/{ticket}".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_pattern: Option<String>,
    /// The first message, with blanks in `{braces}`.
    #[serde(default)]
    pub first_prompt: String,
    /// Only for a kind with remote control. Absent: the setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_control: Option<bool>,
}

/// The state of a session in the usage history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsageState {
    Known(SessionState),
    /// null: the session row was deleted.
    #[default]
    Deleted,
    /// A state this app does not know.
    Unknown,
}

impl<'de> Deserialize<'de> for UsageState {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Option::<serde_json::Value>::deserialize(deserializer)?;
        Ok(match value {
            None | Some(serde_json::Value::Null) => UsageState::Deleted,
            Some(v) => serde_json::from_value(v)
                .map(UsageState::Known)
                .unwrap_or(UsageState::Unknown),
        })
    }
}

impl Serialize for UsageState {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            UsageState::Known(state) => state.serialize(serializer),
            UsageState::Deleted => serializer.serialize_none(),
            UsageState::Unknown => serializer.serialize_str("unknown"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageSession {
    pub id: String,
    /// Null for an agent deleted before Core kept its name.
    #[serde(default)]
    pub name: Option<String>,
    /// None when Core does not say.
    #[serde(default, deserialize_with = "lenient")]
    pub agent: Option<Kind>,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub state: UsageState,
    #[serde(default, deserialize_with = "lenient")]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(default, deserialize_with = "lenient")]
    pub ended_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub worked_seconds: Option<u64>,
    #[serde(default)]
    pub waited_seconds: Option<u64>,
    #[serde(default)]
    pub pull_request: bool,
}

/// What an agent without a name is called.
pub const DELETED_AGENT: &str = "Deleted agent";

impl UsageSession {
    pub fn display_name(&self) -> String {
        match self.name.as_deref().map(str::trim) {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => DELETED_AGENT.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageHistory {
    pub from: NaiveDate,
    pub to: NaiveDate,
    #[serde(default)]
    pub times_since: Option<DateTime<Utc>>,
    #[serde(default, deserialize_with = "entries")]
    pub entries: Vec<UsageEntry>,
    #[serde(default)]
    pub sessions: Vec<UsageSession>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolFileKind {
    Instructions,
    Agent,
    Command,
    Settings,
    /// A kind a newer Core adds.
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolFile {
    pub id: String,
    /// None for a tool this app does not know.
    #[serde(default, deserialize_with = "lenient")]
    pub agent: Option<AgentKind>,
    pub kind: ToolFileKind,
    pub name: String,
    pub path: String,
    pub exists: bool,
    #[serde(default)]
    pub modified_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub size: u64,
    /// Why it cannot be read or saved, in the owner's words.
    #[serde(default)]
    pub problem: Option<String>,
}

/// Not `Debug`: the content can hold secrets and must not reach a log.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolFileContent {
    pub file: ToolFile,
    pub content: String,
    #[serde(default)]
    pub revision: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_usage_session_with_values_from_a_newer_core_still_decodes() {
        let session: UsageSession = serde_json::from_value(json!({
            "id": "s1", "name": "x", "agent": "gemini", "repo": null, "state": "paused",
            "created_at": "2026-12-22T08:00:00Z", "ended_at": null,
            "worked_seconds": null, "waited_seconds": null,
            "pull_request": false
        }))
        .unwrap();
        // A kind of a newer Core keeps its word.
        assert_eq!(session.agent, Some(Kind::from_word("gemini")));
        assert_eq!(session.state, UsageState::Unknown);
    }

    #[test]
    fn an_agent_deleted_before_the_upgrade_may_lack_its_name_tool_state_and_time() {
        let session: UsageSession = serde_json::from_value(json!({
            "id": "s1", "name": null, "agent": null, "state": null, "created_at": null
        }))
        .unwrap();
        assert_eq!(session.display_name(), "Deleted agent");
        assert_eq!(session.agent, None);
        assert_eq!(session.state, UsageState::Deleted);
        assert_eq!(session.created_at, None);
    }

    #[test]
    fn a_file_of_an_unknown_kind_or_tool_decodes() {
        let file: ToolFile = serde_json::from_value(json!({
            "id": "gemini/GEMINI.md", "agent": "gemini", "kind": "memory", "name": "GEMINI.md",
            "path": "/x", "exists": true, "modified_at": null, "size": 1, "problem": null
        }))
        .unwrap();
        assert_eq!(file.agent, None);
        assert_eq!(file.kind, ToolFileKind::Other);
    }

    #[test]
    fn known_values_still_decode_as_themselves() {
        let session: UsageSession = serde_json::from_value(json!({
            "id": "s1", "name": "x", "agent": "codex", "state": "done"
        }))
        .unwrap();
        assert_eq!(session.agent, Some(Kind::CODEX));
        assert_eq!(session.state, UsageState::Known(SessionState::Done));
    }
}
