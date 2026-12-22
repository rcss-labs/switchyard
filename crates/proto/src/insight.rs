//! Usage history, machine load and the AI tools' own files (docs/api.md).

use crate::{AgentKind, SessionState, TokenUsage};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageHistory {
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// When Core began to record state changes; worked and waited times cover nothing earlier.
    pub times_since: Option<DateTime<Utc>>,
    pub entries: Vec<UsageEntry>,
    pub sessions: Vec<UsageSession>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageEntry {
    pub day: NaiveDate,
    pub session_id: String,
    /// None for days recorded before Core kept the model.
    pub model: Option<String>,
    pub usage: TokenUsage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageSession {
    pub id: String,
    /// None for a session deleted before Core kept history: its name is not known.
    pub name: Option<String>,
    /// None when it cannot be told (a deleted session whose models name no tool).
    pub agent: Option<AgentKind>,
    pub repo: Option<String>,
    /// None when the session was discarded.
    pub state: Option<SessionState>,
    /// None when it is not known (see `name`).
    pub created_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    pub worked_seconds: Option<u64>,
    pub waited_seconds: Option<u64>,
    pub approvals_allowed: u32,
    pub approvals_denied: u32,
    pub pull_request: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachinePeriod {
    Hour,
    Day,
}

/// A figure is None when the system does not report it. Never estimated.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Load {
    /// Share of the whole computer, 0 to 100.
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
    pub disk_bytes_per_second: Option<f64>,
    pub network_bytes_per_second: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachinePoint {
    pub at: DateTime<Utc>,
    pub total: Load,
    pub sessions: BTreeMap<String, Load>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessGroup {
    pub name: String,
    pub count: u32,
    pub cpu_percent: f64,
    pub memory_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineSession {
    pub session_id: String,
    /// Heaviest first, at most 8 groups.
    pub processes: Vec<ProcessGroup>,
    pub process_count: u32,
    pub folder_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineDay {
    pub since: DateTime<Utc>,
    pub busiest_at: DateTime<Utc>,
    pub busiest_cpu_percent: f64,
    pub peak_memory_bytes: u64,
    pub agents_written_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineStatus {
    pub cores: u32,
    pub memory_total_bytes: u64,
    pub disk_free_bytes: Option<u64>,
    pub interval_seconds: u32,
    /// Oldest first; the last one is "now".
    pub history: Vec<MachinePoint>,
    pub sessions: Vec<MachineSession>,
    pub today: Option<MachineDay>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolFileKind {
    Instructions,
    Agent,
    Command,
    Settings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolFile {
    pub id: String,
    pub agent: AgentKind,
    pub kind: ToolFileKind,
    pub name: String,
    pub path: String,
    pub exists: bool,
    pub modified_at: Option<DateTime<Utc>>,
    pub size: u64,
    /// Why it cannot be read or saved, in the owner's words.
    pub problem: Option<String>,
}

/// Not `Debug`: the content can hold secrets and must not reach a log.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolFileContent {
    pub file: ToolFile,
    pub content: String,
    pub revision: Option<String>,
}
