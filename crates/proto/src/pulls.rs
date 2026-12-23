//! The pull request of an agent (`pulls.*`): what is shown, and what can be asked. See
//! "Pull requests" in `docs/api.md`.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::rpc::Step;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullState {
    Draft,
    Open,
    Merged,
    Closed,
}

/// Why an open pull request can or cannot be merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeState {
    Ready,
    Conflicts,
    Behind,
    ReviewMissing,
    /// A rule of the repository holds it: a check that must pass, or the like.
    Blocked,
    /// GitHub is still working it out.
    Checking,
}

/// In the order in which checks are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Failed,
    Running,
    Queued,
    Passed,
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullCheck {
    pub id: String,
    pub name: String,
    pub state: CheckState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// What the check itself says, as markdown; may be empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// `pulls.log` can read its log: a check of GitHub Actions.
    #[serde(default)]
    pub has_log: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    pub author: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<DateTime<Utc>>,
}

/// A review conversation that is not resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewThread {
    pub id: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// The line it is about has changed since.
    #[serde(default)]
    pub outdated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub comments: Vec<ReviewComment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub url: String,
    /// `owner/name` of the repository that has the pull request.
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub state: PullState,
    pub branch: String,
    pub base_branch: String,
    /// The commit that is shown; `pulls.merge` takes it back.
    pub head_sha: String,
    /// The branch is in another repository.
    #[serde(default)]
    pub from_fork: bool,
    /// Absent once merged or closed, and for a draft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_state: Option<MergeState>,
    /// Failed first.
    #[serde(default)]
    pub checks: Vec<PullCheck>,
    /// By file and line.
    #[serde(default)]
    pub threads: Vec<ReviewThread>,
    /// A reviewer asked for changes, with or without comments.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changes_requested: bool,
    /// What the repository allows, the one to offer first.
    #[serde(default)]
    pub merge_methods: Vec<MergeMethod>,
    pub fetched_at: DateTime<Utc>,
    /// What could not be read, in plain words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// The answer of `pulls.get`, `pulls.set_url`, `pulls.ready` and `pulls.merge`, and the data of
/// the event `pull_request_changed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullView {
    pub session_id: String,
    /// Absent: none is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull: Option<PullRequest>,
    /// Why it could not be read just now; `pull` is then what was read before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// `pulls.log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckLog {
    pub check_id: String,
    /// The step that failed, when GitHub names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// At most 200 lines around the error.
    pub text: String,
    /// The log is longer than `text`.
    #[serde(default)]
    pub truncated: bool,
}

/// `pulls.send`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullSend {
    /// The message that Core wrote.
    pub text: String,
    /// What the app types into the agent's terminal. Empty when the agent had ended and was
    /// continued with the message.
    #[serde(rename = "type")]
    pub steps: Vec<Step>,
    #[serde(default)]
    pub continued: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullsGet {
    pub id: String,
    /// Ask GitHub now.
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullsSetUrl {
    pub id: String,
    /// Null or empty: forget it.
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullsLog {
    pub id: String,
    pub check_id: String,
}

/// What of the pull request goes to the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullsSend {
    pub id: String,
    #[serde(default)]
    pub checks: Vec<String>,
    #[serde(default)]
    pub threads: Vec<String>,
    /// Every failed check and every unresolved conversation.
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullsReady {
    pub id: String,
    /// `url` of the pull request the owner was shown; absent: whatever the agent follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullsMerge {
    pub id: String,
    pub method: MergeMethod,
    /// `head_sha` of what the owner confirmed.
    pub head_sha: String,
}
