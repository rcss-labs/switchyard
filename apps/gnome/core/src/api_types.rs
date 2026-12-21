//! Result shapes from docs/api.md that `crates/proto` does not define yet.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use switchyard_proto::{Session, TokenUsage};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageSummary {
    pub total: TokenUsage,
    #[serde(default)]
    pub by_session: BTreeMap<String, TokenUsage>,
    /// Models Core has no price for. Their cost is unknown, not zero. Older Cores omit the field.
    #[serde(default)]
    pub unpriced_models: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorStatus {
    pub name: String,
    pub configured: bool,
}

/// Connectors whose tokens Core stores (`connectors.set_token`).
pub const CONNECTOR_NAMES: &[&str] = &["jira", "github", "slack", "op-service-account"];

pub fn connector_label(name: &str) -> &'static str {
    match name {
        "jira" => "Jira API token",
        "github" => "GitHub token",
        "slack" => "Slack token",
        "op-service-account" => "1Password service account token",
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
