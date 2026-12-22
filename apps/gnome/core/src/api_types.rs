//! Result shapes from docs/api.md that `crates/proto` does not define yet.

use serde::Deserialize;
use switchyard_proto::Session;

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
