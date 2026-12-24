//! Old copies of the code, and freeing the disk from them (`copies.*`). See "Copies" in
//! `docs/api.md`.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopiesState {
    Measuring,
    #[default]
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyKind {
    Worktree,
    Scratch,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergedState {
    Merged,
    /// The branch never got a commit of its own.
    Empty,
    NotMerged,
    #[default]
    Unknown,
}

/// Why a copy is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonKind {
    Agent,
    Changed,
    Untracked,
    Ignored,
    Commits,
    NoBranch,
    InProgress,
    Locked,
    Submodules,
    Scratch,
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reason {
    pub kind: ReasonKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// At most 20, plain text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
}

/// A worktree or scratch folder that Switchyard made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkCopy {
    pub id: String,
    pub host: String,
    pub project: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub kind: CopyKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    /// Left out until measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// `bytes` is what was counted when the time ran out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub at_least: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_at: Option<DateTime<Utc>>,
    pub merged: MergedState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_at: Option<DateTime<Utc>>,
    /// Work that exists only here; a copy with any of it is kept.
    pub only_here: Vec<Reason>,
    pub removable: bool,
    /// Freeing it also finishes its agent.
    pub finishes_agent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovedCopy {
    pub id: String,
    pub host: String,
    pub project: String,
    pub path: String,
    /// Left out for a copy that was on no branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub head: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    pub removed_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The removal was asked for and it is not known yet what became of it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_known: bool,
}

/// What became of a copy that was to be freed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FreeState {
    Removed,
    Kept,
    /// The computer did not answer; Core asks again until it knows.
    NotKnown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FreeResult {
    pub id: String,
    pub state: FreeState,
    /// `state` is `removed`.
    pub removed: bool,
    /// Why it was kept, or what went wrong.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The freeing that runs, or ran last.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FreeJob {
    pub total: u32,
    pub done: u32,
    /// The copy that is being removed; left out when the job is over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    pub freed_bytes: u64,
    pub results: Vec<FreeResult>,
    pub stopping: bool,
    /// When the job ended; left out while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
}

/// Result of `copies.*`, and the data of `copies_changed`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copies {
    pub state: CopiesState,
    pub count: u32,
    pub bytes: u64,
    pub removable_count: u32,
    pub removable_bytes: u64,
    /// Left out in an event when only the job moved: the list is as it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copies: Option<Vec<WorkCopy>>,
    /// Removed in the last 7 days.
    #[serde(default)]
    pub removed: Vec<RemovedCopy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<FreeJob>,
    /// Hosts whose copies could not be listed, each with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_listed: Vec<String>,
    /// What the owner added as build output, by project (`copies.build_names`). There
    /// whenever `copies` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_names: Option<BTreeMap<String, Vec<String>>>,
}

/// `copies.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopiesList {
    /// "Measure again".
    #[serde(default)]
    pub measure: bool,
}

/// `copies.free`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyIds {
    pub ids: Vec<String>,
}

/// `copies.restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyRef {
    pub id: String,
}

/// `copies.build_names`: what else counts as build output in a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildNames {
    pub project: String,
    pub names: Vec<String>,
}
