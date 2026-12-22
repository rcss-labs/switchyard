//! Result shapes from docs/api.md that `crates/proto` does not define yet.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use switchyard_proto::{AgentKind, Session, SessionState, UsageEntry};

/// Methods of the usage, machine and tool-file screens (docs/api.md); `crates/proto` does not list them yet.
pub mod insight_method {
    pub const USAGE_HISTORY: &str = "usage.history";
    pub const MACHINE_STATUS: &str = "machine.status";
    pub const TOOL_FILES_LIST: &str = "tool_files.list";
    pub const TOOL_FILES_READ: &str = "tool_files.read";
    pub const TOOL_FILES_SAVE: &str = "tool_files.save";
}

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

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AdminUnlock {
    pub admin_token: String,
    pub expires_at: chrono::DateTime<chrono::Utc>,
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
    /// None for a tool this app does not know, or when Core does not say.
    #[serde(default, deserialize_with = "lenient")]
    pub agent: Option<AgentKind>,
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
    pub approvals_allowed: u32,
    #[serde(default)]
    pub approvals_denied: u32,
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
    #[serde(default)]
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
            "approvals_allowed": 0, "approvals_denied": 0, "pull_request": false
        }))
        .unwrap();
        assert_eq!(session.agent, None);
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
        assert_eq!(session.agent, Some(AgentKind::Codex));
        assert_eq!(session.state, UsageState::Known(SessionState::Done));
    }
}
