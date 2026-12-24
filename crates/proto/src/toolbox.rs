//! Tools and versions as an agent finds them (`sessions.toolbox`). See "Environment" in `docs/api.md`.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// `sessions.toolbox`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionToolbox {
    pub id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refresh: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolboxState {
    #[default]
    Reading,
    Ready,
    NotKnown,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Toolbox {
    pub state: ToolboxState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<DateTime<Utc>>,
    pub tools: Vec<ToolRow>,
    pub path: ToolboxPath,
    pub variables: Vec<VariableRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolRow {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<FoundTool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<FoundTool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub differs: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundTool {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolboxPath {
    pub agent: Vec<String>,
    pub terminal: Vec<String>,
}

/// A variable by its name. A value is never sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariableRow {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub differs: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_agent: bool,
}

/// `agents.refresh_path`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshPath {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}
