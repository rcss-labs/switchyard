//! The plan screen (docs/api.md, "Plan"): every agent's goals and steps in one place, those it
//! stated and those Switchyard sees by itself. It only shows; nothing here decides or checks
//! anything an agent does. Texts come from agents: plain text, never markup.

use crate::rpc::Step;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanState {
    /// Still to come.
    Todo,
    Running,
    Waiting,
    Done,
    Failed,
    Skipped,
}

/// Where a step comes from, so that a fact is never mistaken for a claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepSource {
    /// The agent stated it with `yard plan`.
    Stated,
    /// The agent's own step list, or a subagent's.
    List,
    /// A subagent or background command.
    Worker,
    /// The agent itself: its session.
    Session,
    Pull,
    Check,
    Tag,
    Release,
    /// The owner added it or set its state by hand.
    Owner,
}

/// Where a group or a goal comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanSource {
    Stated,
    /// Derived: the agents of a project that stated nothing.
    Project,
    Owner,
}

/// What the agent said, when what is observed differs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanSaid {
    pub state: PlanState,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanLinkKind {
    Pull,
    Check,
    Tag,
    Release,
}

/// What a click on a step opens, besides its terminal (`session_id`) or subagent (`worker`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanLink {
    pub kind: PlanLinkKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    /// Unique within its goal. Of a stated step: the agent's own id.
    pub id: String,
    pub title: String,
    pub state: PlanState,
    pub source: StepSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The id of the worker in `sessions.workers`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    /// The name of the subagent that does it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Since when it is in this state; for `done`, when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<PlanSaid>,
    /// Stated as running or waiting, and its agent does not work.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<PlanLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanGoal {
    /// Core's, unique in the plan; opaque.
    pub id: String,
    pub title: String,
    pub source: PlanSource,
    /// The agents that work for it.
    pub session_ids: Vec<String>,
    pub done: u32,
    pub total: u32,
    pub steps: Vec<PlanStep>,
    /// When its agent last stated it. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stated_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// All done for a day: one line, until "Show finished".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub folded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanGroup {
    /// Core's, unique in the plan; opaque.
    pub id: String,
    pub title: String,
    pub source: PlanSource,
    pub goals: Vec<PlanGoal>,
}

/// Counts of steps; no other figure exists. Every step is in exactly one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanCounts {
    pub done: u32,
    pub running: u32,
    pub waiting: u32,
    pub failed: u32,
    pub todo: u32,
    pub skipped: u32,
    /// Stated as running or waiting with an agent that does not work: not in those two.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stale: u32,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// One change of a step since the owner looked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanChange {
    pub at: DateTime<Utc>,
    pub group: String,
    pub goal: String,
    pub step: String,
    pub title: String,
    /// Absent: the step is new.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<PlanState>,
    pub to: PlanState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanWaitKind {
    /// An open question of an agent.
    Question,
    /// A step stated as waiting for the owner.
    Step,
    /// A pull request that is ready to merge.
    Pull,
}

/// One thing under "Waits for you".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanWait {
    pub kind: PlanWaitKind,
    pub session_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub since: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Of a `step`: where it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

/// `plan.get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub groups: Vec<PlanGroup>,
    pub counts: PlanCounts,
    /// When the owner last looked, the same for all apps. Absent: never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<DateTime<Utc>>,
    /// Since `seen_at`, newest first, at most 200.
    pub changes: Vec<PlanChange>,
    pub waits: Vec<PlanWait>,
    /// Said as they are: what could not be read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// The text that an agent of Core's computer would be told now; Settings shows it. Always
    /// sent: empty says that nothing is told, and a Core that leaves it out does not say.
    #[serde(default)]
    pub taught_text: String,
}

/// The plan an agent states: `yard plan set` reads this from stdin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatedPlan {
    pub groups: Vec<StatedGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatedGroup {
    pub id: String,
    pub title: String,
    pub goals: Vec<StatedGoal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatedGoal {
    pub id: String,
    pub title: String,
    pub steps: Vec<StatedStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatedStep {
    /// Unique in the agent's whole plan; a step that keeps it keeps its history.
    pub id: String,
    pub title: String,
    pub state: PlanState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The number or the address of a pull request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull: Option<PullRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PullRef {
    Number(u64),
    Url(String),
}

/// `plan.get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanGet {
    /// Whether Core also reads what the plan shows (subagents, tags, releases, pull requests) for
    /// a later answer; left out: yes. An app says `false` while its screen is closed and it only
    /// counts `waits`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<bool>,
}

/// `plan.report`, what `yard plan set` calls. `plan` is a `StatedPlan`; it is taken as a value
/// so that a refusal can name the place: -32602 with `data` `{path, reason}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanReport {
    pub session_id: String,
    pub plan: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanReported {
    pub steps: u32,
}

/// `plan.step`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStepSet {
    pub session_id: String,
    pub id: String,
    pub state: PlanState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
}

/// What the tags of a repository say, as a Runner reads them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagsFound {
    /// The tags that hold the merged commit, the oldest first.
    #[serde(default)]
    pub holding: Vec<String>,
    /// Those of the named tags that there are.
    #[serde(default)]
    pub present: Vec<String>,
}

/// `plan.show`: the answer is `{plan: StatedPlan?}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanShow {
    pub session_id: String,
}

/// `plan.ask`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanAsk {
    pub session_id: String,
}

/// Its answer: what the app types into the agent's terminal, as for `sessions.tell`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanAsked {
    #[serde(rename = "type")]
    pub steps: Vec<Step>,
}

/// `plan.edit`: the owner's additions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PlanEdit {
    AddGroup {
        title: String,
    },
    AddGoal {
        group: String,
        title: String,
    },
    /// A group or a goal.
    Rename {
        id: String,
        title: String,
    },
    /// A goal into `group`, or a group or goal before `before` (absent: last).
    Move {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
    },
    Assign {
        session_id: String,
        goal: String,
    },
    Unassign {
        session_id: String,
    },
    Hide {
        id: String,
    },
    Show {
        id: String,
    },
    /// `state: null` takes the owner's word back.
    SetStep {
        goal: String,
        step: String,
        state: Option<PlanState>,
    },
    /// Only what the owner made.
    Delete {
        id: String,
    },
}
