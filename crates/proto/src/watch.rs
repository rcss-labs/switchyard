//! What Core watches the agents for: going in circles, two agents in one file, and the limits of
//! the plans. It tells the owner; nothing here stops or delays an agent.

use crate::model::{AgentKind, SessionState};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// `sessions.tell`: words for an agent that is working. The answer is `{type: Step[]}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TellSession {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CircleKind {
    SameError,
    NoChange,
}

/// `Session.circles`: the numbers; the app makes the sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Circles {
    pub since: DateTime<Utc>,
    pub kind: CircleKind,
    /// `same_error`: how often that error came; `no_change`: 0.
    pub tries: u32,
    /// `no_change`: the tool calls of the turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calls: Option<u32>,
    /// The line of the error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Nothing in the folder changed since the try with this number; absent: not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_after_try: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CircleTry {
    pub at: DateTime<Utc>,
    pub command: String,
    pub error: String,
    /// The folder changed since the try before; absent: not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_before: Option<bool>,
}

/// `sessions.circles`: the newest 20, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CircleTries {
    pub tries: Vec<CircleTry>,
}

/// `sessions.circles_quiet`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CirclesQuiet {
    pub id: String,
    pub quiet: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollisionLines {
    /// Different places of the file: git can merge them.
    Apart,
    /// They could not be compared.
    Unknown,
    Collide,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollisionSide {
    pub session_id: String,
    pub name: String,
    pub state: SessionState,
    pub branch: String,
    /// The lines of the start that the agent replaced, `[from, to]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<[u32; 2]>,
    /// New, renamed or binary: the file collides as a whole.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_url: Option<String>,
}

/// One file that two or more agents change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collision {
    pub id: String,
    pub project: String,
    /// Absent for this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub path: String,
    pub lines: CollisionLines,
    pub sides: Vec<CollisionSide>,
    /// The session that "Tell the second one" goes to.
    pub second: String,
    pub found_at: DateTime<Utc>,
    pub quiet: bool,
    /// A lock file or the like: listed greyed, never a notice.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollisionPatch {
    pub session_id: String,
    pub patch: String,
    pub cut: bool,
}

/// `collisions.diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollisionDiff {
    pub path: String,
    pub sides: Vec<CollisionPatch>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollisionScope {
    /// This file for these agents.
    Pair,
    /// This file of this project, for everybody.
    File,
    Undo,
}

/// `collisions.quiet`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollisionQuiet {
    pub id: String,
    pub scope: CollisionScope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitSource {
    StatusLine,
    Log,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitWindowId {
    FiveHours,
    Week,
    /// `minutes` says which.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitOutlook {
    FullBeforeReset,
    Enough,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LimitWindow {
    pub id: LimitWindowId,
    /// The length of the window; 0: not told.
    pub minutes: u32,
    /// Absent with a `resets_at` in the past: new since then, no figure yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<DateTime<Utc>>,
    pub as_of: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_at: Option<DateTime<Utc>>,
    pub outlook: LimitOutlook,
    pub reached: bool,
}

/// The limits of one tool's login.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolLimits {
    pub agent: AgentKind,
    /// Set for a host whose login differs from this computer's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    pub source: LimitSource,
    /// Said once in the panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Codex: there are bought credits left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<bool>,
    /// The tool goes on by itself when the limit resets.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub continues_itself: bool,
    pub windows: Vec<LimitWindow>,
}

/// An agent that stopped for a limit and would be continued.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitWait {
    pub session_id: String,
    /// Absent: no reset time is known, nothing will be typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continues_at: Option<DateTime<Utc>>,
}

/// `limits.get`, and the payload of `limits_changed`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub tools: Vec<ToolLimits>,
    pub waiting: Vec<LimitWait>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_agent: Option<AgentKind>,
}

/// `Session.limit_stop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitStop {
    pub agent: AgentKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<LimitWindowId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<DateTime<Utc>>,
    /// How often in a row Switchyard continued it without a message of the owner.
    pub continued: u32,
}

/// `hook.status_line`: what `yard statusline` read. Only `yard` calls it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusLineReport {
    pub session_id: String,
    /// `rate_limits` as Claude Code gave it; null when it gave none.
    #[serde(default)]
    pub rate_limits: serde_json::Value,
    /// The owner's own setting `autoContinueAtUsageLimit` is not off.
    pub auto_continue: bool,
    /// The owner's status line command failed or took too long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[cfg(test)]
mod tests {
    use crate::model::Settings;
    use serde_json::json;

    /// The two that type or choose for the owner are off until the owner turns them on.
    #[test]
    fn settings_from_before_have_the_notices_on_and_the_switches_off() {
        let old: Settings = serde_json::from_value(json!({"poll_interval_seconds": 300})).unwrap();
        assert!(old.notice_circles && old.limit_notices);
        assert!(!old.continue_after_limit && !old.suggest_agent_by_limits);
    }
}
