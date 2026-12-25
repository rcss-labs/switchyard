//! A timeline of all agents (`timeline.get`). See "Timeline" in `docs/api.md`.

use crate::{AgentKind, WaitingReason};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// `timeline.get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineGet {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    /// What one pixel stands for; shorter pieces are joined into `mixed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution_seconds: Option<u64>,
    /// A picture that can be read: `from` may move later, long times in which nothing happened come
    /// as `breaks`, and pieces too narrow for an eye are joined.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timeline {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub states_since: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details_since: Option<DateTime<Utc>>,
    pub gaps: Vec<TimeSpan>,
    /// This is the picture that `fit` asked for: an app joins no pieces again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fit: bool,
    /// Long times with nothing to show, for an axis that folds them. Only with `fit`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub breaks: Vec<TimeSpan>,
    pub lanes: Vec<Lane>,
    pub at_once: Vec<AtOnce>,
    pub waited: Waited,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more_lanes: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeSpan {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
}

/// How many agents worked and waited for an answer from `at` to the next entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtOnce {
    pub at: DateTime<Utc>,
    pub working: u32,
    pub waiting: u32,
}

/// The `waited` pieces of all agents: the time something was asked of the owner.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waited {
    /// The time in which at least one agent waited; never more than the span.
    pub seconds: u64,
    /// Added up over the agents.
    pub added_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longest: Option<LongestWait>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LongestWait {
    pub session_id: String,
    pub from: DateTime<Utc>,
    pub seconds: u64,
    pub reason: WaitingReason,
}

/// One agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lane {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// Removed, and there for less than a minute: apps say only how many such there are.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub short: bool,
    pub pieces: Vec<Piece>,
    pub marks: Vec<LaneMark>,
    pub worked_seconds: u64,
    pub waited_seconds: u64,
    pub your_turn_seconds: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PieceKind {
    Worked,
    /// A question, a terminal question or an interrupted run is open.
    Waited,
    /// Finished, the owner's turn: nothing is asked and no pull request is open.
    YourTurn,
    Review,
    Limit,
    Failed,
    Ended,
    Mixed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub kind: PieceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<WaitingReason>,
    /// The step of the plan in progress, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// Of a wait that several were joined into: how many.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<u32>,
    /// And how long they were without what lies between them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waited_seconds: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneMarkKind {
    Subagent,
    Question,
    PullOpened,
    ChecksFailed,
    Merged,
    Tag,
    Circles,
    Step,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneMark {
    pub at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<DateTime<Utc>>,
    pub kind: LaneMarkKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// How many marks this one stands for, when more than one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}
