//! How far each agent is (`sessions.progress`, `Session.progress`). See "Progress" in
//! `docs/api.md`. Every text comes from the agent: plain text, never markup.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// With this set to 1, Claude Code offers its task tools to every model. An owner who has it in
/// the environment keeps what is there.
pub const CLAUDE_STEP_LISTS_VARIABLE: &str = "CLAUDE_CODE_ENABLE_TODO_TOOLS";

/// What the row of a running agent shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// Since the owner's last message; absent while the agent does not work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_since: Option<DateTime<Utc>>,
    /// Steps of the list of `main` that are done, of `total`.
    pub done: u32,
    pub total: u32,
    /// The step in progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// The last action: "Runs: cargo test upload".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_at: Option<DateTime<Utc>>,
    pub has_list: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    #[default]
    Pending,
    InProgress,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressStep {
    pub text: String,
    pub state: StepState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressList {
    /// `main` or the subagent's id as in `sessions.workers`.
    pub worker: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub steps: Vec<ProgressStep>,
    pub updated_at: DateTime<Utc>,
}

/// Result of `sessions.progress`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionProgress {
    pub lists: Vec<ProgressList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
}
