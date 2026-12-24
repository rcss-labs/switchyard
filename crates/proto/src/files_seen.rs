//! Which files an agent read and changed (`sessions.files`). See "Files" in `docs/api.md`.

use crate::AgentKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// What "never opened" is compared with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Against {
    #[default]
    Near,
    Given,
    All,
}

/// `sessions.files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionFiles {
    pub id: String,
    #[serde(default)]
    pub against: Against,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenFiles {
    pub tool: AgentKind,
    pub reads_known: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<DateTime<Utc>>,
    pub read: Vec<SeenFile>,
    pub changed: Vec<SeenFile>,
    pub created: Vec<SeenFile>,
    pub unread_changed: Vec<String>,
    pub never: Vec<String>,
    pub never_total: u32,
    /// `false`: which files were never opened cannot be told, so `never` says nothing.
    #[serde(default = "known", skip_serializing_if = "is_known")]
    pub never_known: bool,
    /// Sentences for the owner, each said once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more: Option<SeenMore>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenFile {
    pub path: String,
    pub times: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workers: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_command: bool,
}

/// How many entries of each list are not sent or no longer kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenMore {
    #[serde(default, skip_serializing_if = "crate::model::is_zero")]
    pub read: u32,
    #[serde(default, skip_serializing_if = "crate::model::is_zero")]
    pub changed: u32,
    #[serde(default, skip_serializing_if = "crate::model::is_zero")]
    pub created: u32,
    #[serde(default, skip_serializing_if = "crate::model::is_zero")]
    pub never: u32,
}

/// `Session.files`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenCounts {
    pub read: u32,
    pub changed: u32,
}

fn known() -> bool {
    true
}

fn is_known(known: &bool) -> bool {
    *known
}
