//! What agents should know (`teach.*`): corrections the owner made more than once. See "Say it
//! once" in `docs/api.md`. Every text is plain text, never markup.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// `teach.list` and `teach.look`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeachProject {
    /// The path, as in `projects.list`.
    pub project: String,
}

/// `teach.add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeachAdd {
    pub project: String,
    pub id: String,
    /// The line as the owner changed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
}

/// `teach.refuse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeachRefuse {
    pub project: String,
    pub id: String,
    /// "Propose again".
    #[serde(default)]
    pub undo: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeachState {
    #[default]
    Idle,
    Looking,
    Failed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeachEntryState {
    #[default]
    Open,
    Adding,
    Branch,
    PullRequest,
    Merged,
    AlreadyThere,
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeachEntry {
    pub id: String,
    /// The owner's own words.
    pub said: String,
    /// In how many conversations it was said.
    pub conversations: u32,
    /// The line proposed for the files.
    pub line: String,
    pub state: TeachEntryState,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeachView {
    pub project: String,
    pub state: TeachState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looked_at: Option<DateTime<Utc>>,
    /// How far back a look reads.
    pub days: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// What was left out, or what the owner should know.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    pub entries: Vec<TeachEntry>,
}
