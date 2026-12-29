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
    /// The engine of the agent that used it. None when that is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentKind>,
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
    /// None from an older Core and until Docker was looked at for the first time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker: Option<DockerStatus>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockerState {
    Running,
    /// No Docker socket on this computer.
    NotInstalled,
    /// There is a socket, but nothing answers.
    NotRunning,
    /// The owner's account may not use the socket.
    NoAccess,
    /// A state this version does not know.
    #[default]
    #[serde(other)]
    Unknown,
}

/// Docker on this computer. Everything but `state` is empty unless it is `running`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockerStatus {
    pub state: DockerState,
    /// What the engine calls itself, for example "Docker Desktop".
    pub name: Option<String>,
    pub version: Option<String>,
    pub images_bytes: Option<u64>,
    pub volumes_bytes: Option<u64>,
    /// Running containers, by name.
    pub containers: Vec<MachineContainer>,
}

/// How a container is tied to an agent. Never guessed from names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerRelation {
    /// Started from the agent's own folder, or using a folder inside it.
    OwnFolder,
    /// Started from the repository the agent works in, but not from the agent's own folder.
    Repository,
    #[default]
    #[serde(other)]
    None,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerHealth {
    Healthy,
    Starting,
    Unhealthy,
    /// It has no health check.
    #[default]
    #[serde(other)]
    None,
}

/// A running container. Text in it comes from images and Compose files: show it as text only.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MachineContainer {
    /// The first 12 characters of the id.
    pub id: String,
    pub name: String,
    pub image: String,
    /// Compose project and service.
    pub project: Option<String>,
    pub service: Option<String>,
    /// Set exactly when `relation` is not `none`.
    pub session_id: Option<String>,
    pub relation: ContainerRelation,
    pub health: ContainerHealth,
    /// Now; processor as a share of the whole computer, like everywhere else.
    pub load: Load,
    /// None when it has no limit of its own.
    pub memory_limit_bytes: Option<u64>,
    /// Processor share over the period, oldest first, one entry for each point of
    /// `MachineStatus.history`; None where the container did not run or was not read.
    pub cpu_history: Vec<Option<f64>>,
    /// "8081 -> 8080"; only published ports.
    pub ports: Vec<String>,
    /// The folder it was started from (Compose).
    pub folder: Option<String>,
    /// "/on/this/computer -> /in/the/container"
    pub mounts: Vec<String>,
    /// Names of its volumes.
    pub volumes: Vec<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub restarts: u32,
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
