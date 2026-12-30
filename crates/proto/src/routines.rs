//! Routines: an agent that starts by itself at set times with a set prompt. See "Routines" in
//! `docs/api.md`.

use crate::model::AgentKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Core has `routines.*`, the event `routines_changed` and `Session.routine`.
pub const CAPABILITY_ROUTINES: &str = "routines";

/// `{}` -> `Routine[]`.
pub const METHOD_ROUTINES_LIST: &str = "routines.list";
/// `SaveRoutine` -> `Routine`.
pub const METHOD_ROUTINES_SAVE: &str = "routines.save";
/// `{id}` -> `{}`.
pub const METHOD_ROUTINES_DELETE: &str = "routines.delete";
/// `EnableRoutine` -> `Routine`.
pub const METHOD_ROUTINES_ENABLE: &str = "routines.enable";
/// `{id}` -> `Routine`.
pub const METHOD_ROUTINES_RUN_NOW: &str = "routines.run_now";
/// `{id}` -> `RoutineRun[]`, the newest first.
pub const METHOD_ROUTINES_RUNS: &str = "routines.runs";
/// `ProposeRoutine` -> `Routine`. What an agent sends; it does nothing until it is approved.
pub const METHOD_ROUTINES_PROPOSE: &str = "routines.propose";
/// `ProposalAnswer` -> `Routine`.
pub const METHOD_ROUTINES_APPROVE: &str = "routines.approve";
/// `ProposalAnswer` -> `Routine`, or `{}` when the proposal was of a new routine.
pub const METHOD_ROUTINES_REJECT: &str = "routines.reject";
/// `{}` -> `RoutineConnection[]`: names and kinds only, for `yard`.
pub const METHOD_ROUTINES_CONNECTIONS: &str = "routines.connections";
/// `{}` -> `{problem?: string}`: a sentence for the owner when the file of the routines could not
/// be read. It names the file.
pub const METHOD_ROUTINES_PROBLEM: &str = "routines.problem";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

/// Times are of Core's computer, in its time zone of the moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RoutineSchedule {
    /// Every one of `times` ("09:00") on every one of `days`.
    Weekly {
        days: Vec<Weekday>,
        times: Vec<String>,
    },
    /// "2027-01-04T09:00".
    Once { at: String },
}

/// Where the agent of a run works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RoutineWorkspace {
    /// A new worktree and branch of the repository for each run.
    Worktree {
        repo_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_branch: Option<String>,
    },
    /// An existing folder.
    Folder { path: String },
    /// A folder of the routine's own, the same for each run.
    Own,
}

/// A routine as it is entered, saved and proposed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineInput {
    /// Absent: a new routine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub prompt: String,
    pub schedule: RoutineSchedule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub workspace: RoutineWorkspace,
    /// Ids of saved connections.
    #[serde(default)]
    pub connections: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_control: Option<bool>,
}

/// A routine as `routines.list` gives it: the fields of `RoutineInput` and what Core knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Routine {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub schedule: RoutineSchedule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub workspace: RoutineWorkspace,
    #[serde(default)]
    pub connections: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_control: Option<bool>,
    pub enabled: bool,
    /// False: an agent proposed it and the owner has not said yes. It runs nothing.
    pub approved: bool,
    /// Absent: switched off, or nothing is to come.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run: Option<DateTime<Utc>>,
    /// It is due, and no app that can host a terminal is open.
    #[serde(default)]
    pub waits_for_app: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<RoutineRun>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<RoutineProposal>,
}

/// What an agent asks to be done with a routine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineProposal {
    /// The name of the agent that proposed it.
    pub by: String,
    /// Sent back with `approve` and `reject`, so that only what was shown is answered.
    pub at: DateTime<Utc>,
    pub routine: RoutineInput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Starting,
    Running,
    /// For the owner.
    Waiting,
    Finished,
    Failed,
    Skipped,
    /// No agent was made: the owner has to put something right.
    NeedsYou,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineRun {
    pub id: String,
    pub routine_id: String,
    pub at: DateTime<Utc>,
    /// Started with "Run now".
    pub by_hand: bool,
    pub state: RunState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// With `finished`: the start of the agent's last message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
}

/// `Session.routine`: the routine that started the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRoutine {
    pub id: String,
    pub name: String,
    pub run_id: String,
}

/// `routines.save`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveRoutine {
    pub routine: RoutineInput,
}

/// `routines.enable`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnableRoutine {
    pub id: String,
    pub on: bool,
}

/// `routines.propose`. Who asks is worked out from the calling process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposeRoutine {
    /// The routine to change; absent: a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub routine: RoutineInput,
}

/// `routines.approve` and `routines.reject`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalAnswer {
    pub id: String,
    /// The `at` of the proposal that was shown.
    pub at: DateTime<Utc>,
}

/// One of `routines.connections`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineConnection {
    pub id: String,
    pub name: String,
    /// The protocol, as `Server.protocol`.
    pub kind: String,
}
