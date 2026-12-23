//! JSON-RPC 2.0 envelope, method names and request parameters.
//! Framing: one JSON object per line (LF), UTF-8.

use crate::model::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub jsonrpc: String,
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl Request {
    pub fn new(id: u64, method: &str, params: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id,
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub jsonrpc: String,
    /// Null when the request could not be parsed.
    pub id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl Response {
    pub fn ok(id: u64, result: Value) -> Self {
        Self {
            jsonrpc: "2.0".into(),
            id: Some(id),
            result: Some(result),
            error: None,
        }
    }
    pub fn err(id: Option<u64>, code: i64, message: impl Into<String>) -> Self {
        let error = RpcError {
            code,
            message: message.into(),
        };
        Self {
            jsonrpc: "2.0".into(),
            id,
            result: None,
            error: Some(error),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

pub mod error_code {
    pub const PARSE: i64 = -32700;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL: i64 = -32603;
    pub const NOT_FOUND: i64 = -32001;
    pub const ADMIN_REQUIRED: i64 = -32002;
    pub const POLICY_DENIED: i64 = -32003;
    pub const CREDENTIALS_UNAVAILABLE: i64 = -32004;
    pub const CONFLICT: i64 = -32005;
}

/// Server push, sent as a JSON-RPC notification with method `event`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
// Events are short-lived and few, so boxing `Session` would only burden callers.
#[allow(clippy::large_enum_variant)]
pub enum Event {
    SessionChanged(Session),
    SessionRemoved {
        id: String,
    },
    ApprovalRequested(Approval),
    ApprovalDecided(Approval),
    InboxChanged {
        unseen: u32,
    },
    HostChanged(Host),
    /// Sent to the connections that called `terminals.register`: create a terminal for this
    /// session (shown or not) and run `yard run <session_id>` in it.
    TerminalWanted {
        session_id: String,
    },
    /// Skills, plugins or marketplaces changed; clients re-list.
    ExtensionsChanged {},
    /// The updater moved on: found a release, made progress, or failed.
    UpdateChanged(UpdateStatus),
    /// Something to show as a native notification.
    Notice {
        kind: NoticeKind,
        title: String,
        body: String,
        session_id: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    PlanReady,
    ApprovalNeeded,
    AgentFinished,
    AgentFailed,
    CredentialsExpiring,
    SsoLoginNeeded,
    UpdateAvailable,
}

pub mod method {
    pub const SYSTEM_PING: &str = "system.ping";
    pub const EVENTS_SUBSCRIBE: &str = "events.subscribe";
    pub const ADMIN_UNLOCK: &str = "admin.unlock";
    pub const SESSIONS_LIST: &str = "sessions.list";
    pub const SESSIONS_GET: &str = "sessions.get";
    pub const SESSIONS_CREATE: &str = "sessions.create";
    pub const SESSIONS_ATTACH_COMMAND: &str = "sessions.attach_command";
    pub const SESSIONS_APPROVE_PLAN: &str = "sessions.approve_plan";
    pub const SESSIONS_REQUEST_PLAN_CHANGES: &str = "sessions.request_plan_changes";
    pub const SESSIONS_RETRY: &str = "sessions.retry";
    pub const SESSIONS_FINISH: &str = "sessions.finish";
    pub const SESSIONS_GRADUATE: &str = "sessions.graduate";
    pub const SESSIONS_DISCARD: &str = "sessions.discard";
    pub const SESSIONS_REMOVE: &str = "sessions.remove";
    pub const SESSIONS_LINK_SOURCE: &str = "sessions.link_source";
    pub const SESSIONS_SET_OVERRIDES: &str = "sessions.set_overrides";
    pub const SESSIONS_BRIEF: &str = "sessions.brief";
    pub const SESSIONS_PLAN: &str = "sessions.plan";
    pub const SESSIONS_DIFF: &str = "sessions.diff";
    pub const SESSIONS_RULES: &str = "sessions.rules";
    pub const APPROVALS_LIST: &str = "approvals.list";
    pub const APPROVALS_DECIDE: &str = "approvals.decide";
    pub const HOOK_CHECK: &str = "hook.check";
    pub const HOOK_EVENT: &str = "hook.event";
    pub const CREDS_AWS: &str = "creds.aws";
    pub const CREDS_GIT: &str = "creds.git";
    pub const INBOX_LIST: &str = "inbox.list";
    pub const INBOX_REFRESH: &str = "inbox.refresh";
    pub const INBOX_MARK_SEEN: &str = "inbox.mark_seen";
    pub const INBOX_DISMISS: &str = "inbox.dismiss";
    pub const INBOX_DISMISS_MANY: &str = "inbox.dismiss_many";
    pub const POLICIES_LIST: &str = "policies.list";
    pub const POLICIES_SAVE: &str = "policies.save";
    pub const POLICIES_DELETE: &str = "policies.delete";
    pub const SETTINGS_GET: &str = "settings.get";
    pub const SETTINGS_SAVE: &str = "settings.save";
    pub const CREDENTIALS_LIST: &str = "credentials.list";
    pub const CREDENTIALS_SAVE: &str = "credentials.save";
    pub const CREDENTIALS_DELETE: &str = "credentials.delete";
    pub const HOSTS_LIST: &str = "hosts.list";
    pub const HOSTS_ADD: &str = "hosts.add";
    pub const HOSTS_REMOVE: &str = "hosts.remove";
    pub const REPOS_LIST: &str = "repos.list";
    pub const REPOS_SAVE: &str = "repos.save";
    pub const EXTENSIONS_LIST: &str = "extensions.list";
    pub const EXTENSIONS_WARNINGS: &str = "extensions.warnings";
    pub const EXTENSIONS_GET: &str = "extensions.get";
    pub const EXTENSIONS_SET_ENABLED: &str = "extensions.set_enabled";
    pub const EXTENSIONS_AVAILABLE: &str = "extensions.available";
    pub const EXTENSIONS_INSTALL: &str = "extensions.install";
    pub const EXTENSIONS_UPDATE: &str = "extensions.update";
    pub const EXTENSIONS_REMOVE: &str = "extensions.remove";
    pub const MARKETPLACES_LIST: &str = "marketplaces.list";
    pub const MARKETPLACES_ADD: &str = "marketplaces.add";
    pub const MARKETPLACES_REMOVE: &str = "marketplaces.remove";
    pub const NOTES_LIST: &str = "notes.list";
    pub const NOTES_EXPORT: &str = "notes.export";
    pub const USAGE_SUMMARY: &str = "usage.summary";
    pub const USAGE_HISTORY: &str = "usage.history";
    pub const MACHINE_STATUS: &str = "machine.status";
    pub const TOOL_FILES_LIST: &str = "tool_files.list";
    pub const TOOL_FILES_READ: &str = "tool_files.read";
    pub const TOOL_FILES_SAVE: &str = "tool_files.save";
    pub const CONNECTORS_LIST: &str = "connectors.list";
    pub const CONNECTORS_SET_TOKEN: &str = "connectors.set_token";
    pub const AGENTS_PROGRAMS: &str = "agents.programs";
    pub const UPDATES_STATUS: &str = "updates.status";
    pub const UPDATES_CHECK: &str = "updates.check";
    pub const UPDATES_INSTALL: &str = "updates.install";
    pub const RUNS_CLAIM: &str = "runs.claim";
    pub const RUNS_STARTED: &str = "runs.started";
    pub const RUNS_EXITED: &str = "runs.exited";
    pub const RUNS_ADOPT: &str = "runs.adopt";
    pub const RUNS_STOP_ALL: &str = "runs.stop_all";
    pub const TERMINALS_REGISTER: &str = "terminals.register";
    pub const SESSIONS_CONTINUE: &str = "sessions.continue";
    pub const HOOK_PERMISSION: &str = "hook.permission";
    pub const HOSTS_CHECK: &str = "hosts.check";
    pub const WORKSPACE_SUGGEST: &str = "workspace.suggest";
    /// Notifications Core pushes on a run's own connection (no `id`, no answer).
    pub const RUN_RESTART: &str = "restart";
    pub const RUN_STOP: &str = "stop";
}

/// The capability named in `system.ping` once Core serves `runs.*` and offers launches.
pub const CAPABILITY_DIRECT_TERMINAL: &str = "direct_terminal";

/// Result of `system.ping`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ping {
    pub version: String,
    /// Optional features of this Core. Unknown names are ignored; absent for an older Core.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
}

impl Ping {
    pub fn has(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c == capability)
    }
}

/// `runs.claim`: take the offered launch of a session. The result is a `Launch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimRun {
    pub session_id: String,
    /// Stop the live run of this session first, then claim a resume (`yard attach`, "Bring it here").
    #[serde(default)]
    pub take_over: bool,
    /// The id the caller gave `terminals.register`; absent for `yard run` in the owner's own terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

/// `runs.started`: the CLI is running. Sent on the connection that claimed the run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunStarted {
    pub run_id: String,
    pub pid: u32,
    pub pgid: u32,
    /// The start time of `pid` in Unix microseconds, as the machine screen reports it. A pid whose
    /// start time differs by 2 s or more is another process.
    pub process_start_time: u64,
}

/// `runs.exited`: the run ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunExited {
    /// Needed because a restarted Core may not know the run (it was not adopted in time).
    pub session_id: String,
    pub run_id: String,
    #[serde(flatten)]
    pub exit: RunExit,
}

/// `runs.adopt`: `yard run` found Core again while its CLI kept running.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptRun {
    pub session_id: String,
    pub run_id: String,
    pub generation: u64,
    pub pid: u32,
    pub pgid: u32,
    pub process_start_time: u64,
}

/// `runs.stop_all`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopAll {
    pub reason: StopReason,
}

/// Result of `runs.stop_all`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopAllResult {
    /// Runs that ended.
    pub stopped: u32,
    /// Runs still live when the 10 s limit passed.
    pub remaining: u32,
}

/// `terminals.register`: this connection can host agent terminals. Calling it again updates
/// `on_screen`. The registration ends when the connection closes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterTerminal {
    /// Chosen by the client, stable while it runs.
    pub client_id: String,
    /// The session whose terminal the owner is looking at, resumed first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_screen: Option<String>,
}

/// `hook.permission`: a `PermissionRequest` hook (Claude, Codex) or a Codex `PreToolUse` check
/// waits for the owner's decision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HookPermission {
    pub session_id: String,
    pub tool_name: String,
    pub tool_input: Value,
    #[serde(default)]
    pub cwd: Option<String>,
    /// Wait for this approval (the id `hook.check` returned). Absent: the session's newest pending one.
    #[serde(default)]
    pub approval_id: Option<String>,
    /// The longest the hook can wait. Core waits at most this long, and never longer than 3540 s.
    #[serde(default)]
    pub wait_seconds: Option<u32>,
}

/// Result of `hook.permission`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookPermissionVerdict {
    pub answer: PermissionAnswer,
    /// The owner's note (deny) or the reason for the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// One agent CLI on a host, as `hosts.check` found it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliCheck {
    pub agent: AgentKind,
    pub found: bool,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    /// Null when the CLI offers no way to tell.
    #[serde(default)]
    pub logged_in: Option<bool>,
    /// Why it cannot be used, in the owner's words.
    #[serde(default)]
    pub problem: Option<String>,
}

/// Result of `hosts.check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostCheck {
    pub host: String,
    /// The Core link to the host's Runner is up.
    pub connected: bool,
    /// Claude Code, then Codex.
    pub clis: Vec<CliCheck>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkspaceRequest {
    Worktree {
        repo_path: String,
        #[serde(default)]
        branch: Option<String>,
        #[serde(default)]
        base_branch: Option<String>,
    },
    Folder {
        path: String,
    },
    Scratch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateSession {
    #[serde(default)]
    pub name: Option<String>,
    pub workspace: WorkspaceRequest,
    #[serde(default)]
    pub source_item_id: Option<String>,
    #[serde(default)]
    pub agent: Option<AgentKind>,
    #[serde(default)]
    pub policy: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub first_prompt: Option<String>,
    #[serde(default)]
    pub plan_first: Option<bool>,
    /// Claude only: let the owner follow and steer this agent from claude.ai or the Claude app.
    /// Absent: the setting `remote_control`. Ignored for Codex, which cannot do it for one agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_control: Option<bool>,
    #[serde(default)]
    pub overrides: BTreeMap<Capability, RuleMode>,
    /// Claude only: load no project settings, CLAUDE.md or skills, so repository hooks cannot
    /// run. Off by default.
    #[serde(default)]
    pub isolate_project: Option<bool>,
    /// The owner accepts that the repository's own Claude hooks and MCP servers run outside the
    /// policy. Required when the repository has any.
    #[serde(default)]
    pub trust_project_hooks: Option<bool>,
    /// Folders to open for this session from the start, on the session's host: writes there count
    /// as inside the workspace. Places that may never be opened are refused (-32602).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_folders: Vec<String>,
}

/// `updates.install`: the version the owner saw and agreed to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstallUpdate {
    pub version: String,
    /// The owner agreed that running agents are stopped for it. Only looked at by a Core with the
    /// capability `direct_terminal`.
    #[serde(default)]
    pub stop_agents: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecideApproval {
    pub id: String,
    pub decision: ApprovalDecision,
    pub answered_from: AnsweredFrom,
    #[serde(default)]
    pub note: Option<String>,
    /// Required for `always`.
    #[serde(default)]
    pub admin_token: Option<String>,
    /// Only with `session` and an approval that has `folder`: open that folder for the rest of
    /// the session (the agent restarts with its conversation). Without it a decision means
    /// exactly what it did before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open_folder: bool,
}

/// Tool call reported by an agent's PreToolUse hook.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HookCheck {
    pub session_id: String,
    pub tool_name: String,
    pub tool_input: Value,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HookVerdict {
    pub mode: RuleMode,
    pub capability: Capability,
    pub reason: String,
    #[serde(default)]
    pub approval_id: Option<String>,
    /// Every other gated part of a compound command (capability and detail).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<crate::model::GatedPart>,
    /// With `ask`: Claude shows no dialog for this call, so it is told to wait for the owner's
    /// answer in Switchyard, like Codex.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_dialog: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HookEvent {
    pub session_id: String,
    /// The CLI's own event name, e.g. `Stop`, `Notification`, `PostToolUse`.
    pub event: String,
    #[serde(default)]
    pub payload: Value,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn older_payloads_without_the_new_fields_still_parse() {
        let usage: TokenUsage = serde_json::from_value(json!({
            "input_tokens": 1, "output_tokens": 2, "cache_read_tokens": 3,
            "cache_write_tokens": 4, "estimated_cost_usd": 0.5
        }))
        .unwrap();
        assert!(usage.unpriced_models.is_empty());
        let summary: UsageSummary =
            serde_json::from_value(json!({"total": usage, "by_session": {}})).unwrap();
        assert!(summary.unpriced_models.is_empty());
    }

    #[test]
    fn settings_stored_before_the_suggestion_switch_still_load_with_it_on() {
        let old = json!({"poll_interval_seconds": 300, "sandbox_agents": false});
        let settings: Settings = serde_json::from_value(old).unwrap();
        assert!(settings.suggest_workspace);
        assert_eq!(settings.poll_interval_seconds, 300);
    }

    #[test]
    fn create_session_accepts_the_minimal_scratch_request() {
        let parsed: CreateSession =
            serde_json::from_value(json!({"workspace": {"kind": "scratch"}})).unwrap();
        assert_eq!(parsed.workspace, WorkspaceRequest::Scratch);
        assert!(parsed.overrides.is_empty());
    }

    #[test]
    fn stored_sessions_and_approvals_from_before_folders_still_load() {
        let approval: Approval = serde_json::from_value(json!({
            "id": "a", "session_id": "s", "capability": "files_outside_workspace",
            "detail": "write outside workspace: /x", "requested_at": "2026-12-01T00:00:00Z"
        }))
        .unwrap();
        assert_eq!(approval.folder, None);
        let encoded = serde_json::to_value(&approval).unwrap();
        assert!(encoded.get("folder").is_none(), "omitted when absent");
        let decide: DecideApproval = serde_json::from_value(
            json!({"id": "a", "decision": "session", "answered_from": "app"}),
        )
        .unwrap();
        assert!(
            !decide.open_folder,
            "without it a decision means what it always did"
        );
        let create: CreateSession =
            serde_json::from_value(json!({"workspace": {"kind": "scratch"}})).unwrap();
        assert!(create.extra_folders.is_empty());
    }

    #[test]
    fn capability_keyed_maps_round_trip_as_json_objects() {
        let rules = BTreeMap::from([(Capability::AwsWriteProd, RuleMode::Block)]);
        let encoded = serde_json::to_value(&rules).unwrap();
        assert_eq!(encoded, json!({"aws_write_prod": "block"}));
        assert_eq!(
            serde_json::from_value::<BTreeMap<Capability, RuleMode>>(encoded).unwrap(),
            rules
        );
    }

    #[test]
    fn tamper_capability_uses_its_wire_name() {
        let encoded = serde_json::to_value(Capability::TamperWithGuardrails).unwrap();
        assert_eq!(encoded, json!("tamper_with_guardrails"));
    }

    #[test]
    fn events_are_tagged_with_type_and_data() {
        let encoded = serde_json::to_value(Event::InboxChanged { unseen: 3 }).unwrap();
        assert_eq!(
            encoded,
            json!({"type": "inbox_changed", "data": {"unseen": 3}})
        );
    }
}

#[cfg(test)]
mod direct_terminal_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ping_without_capabilities_parses_and_empty_ones_are_not_written() {
        let old: Ping = serde_json::from_value(json!({"version": "0.1.1"})).unwrap();
        assert!(old.capabilities.is_empty());
        assert!(!old.has(CAPABILITY_DIRECT_TERMINAL));
        assert_eq!(
            serde_json::to_value(&old).unwrap(),
            json!({"version": "0.1.1"})
        );
        let new: Ping = serde_json::from_value(
            json!({"version": "0.1.2", "capabilities": ["direct_terminal", "future_thing"]}),
        )
        .unwrap();
        assert!(new.has(CAPABILITY_DIRECT_TERMINAL));
    }

    #[test]
    fn run_requests_parse_from_the_documented_shapes() {
        let claim: ClaimRun = serde_json::from_value(json!({"session_id": "s"})).unwrap();
        assert!(!claim.take_over);
        assert_eq!(claim.client_id, None);
        let exited: RunExited = serde_json::from_value(
            json!({"session_id": "s", "run_id": "r", "exit_code": 0, "cause": "exited"}),
        )
        .unwrap();
        assert_eq!(exited.exit.exit_code, Some(0));
        assert_eq!(exited.exit.cause, ExitCause::Exited);
        let wire = serde_json::to_value(&exited).unwrap();
        assert_eq!(wire["run_id"], "r");
        assert_eq!(wire["session_id"], "s");
        assert_eq!(wire["cause"], "exited", "RunExit is flattened");
        let adopt: AdoptRun = serde_json::from_value(json!({
            "session_id": "s", "run_id": "r", "generation": 4, "pid": 10, "pgid": 10,
            "process_start_time": 1_700_000_000_000_000u64
        }))
        .unwrap();
        assert_eq!(adopt.generation, 4);
    }

    #[test]
    fn permission_hook_answers_have_wire_names() {
        let v = HookPermissionVerdict {
            answer: PermissionAnswer::Undecided,
            message: None,
        };
        assert_eq!(
            serde_json::to_value(&v).unwrap(),
            json!({"answer": "undecided"})
        );
        let p: HookPermission = serde_json::from_value(
            json!({"session_id": "s", "tool_name": "Bash", "tool_input": {"command": "ls"}}),
        )
        .unwrap();
        assert!(p.approval_id.is_none() && p.wait_seconds.is_none());
    }

    #[test]
    fn terminal_wanted_is_an_event_and_methods_have_their_names() {
        let encoded = serde_json::to_value(Event::TerminalWanted {
            session_id: "s1".into(),
        })
        .unwrap();
        assert_eq!(
            encoded,
            json!({"type": "terminal_wanted", "data": {"session_id": "s1"}})
        );
        assert_eq!(method::RUNS_CLAIM, "runs.claim");
        assert_eq!(method::RUNS_STARTED, "runs.started");
        assert_eq!(method::RUNS_EXITED, "runs.exited");
        assert_eq!(method::RUNS_ADOPT, "runs.adopt");
        assert_eq!(method::RUNS_STOP_ALL, "runs.stop_all");
        assert_eq!(method::TERMINALS_REGISTER, "terminals.register");
        assert_eq!(method::SESSIONS_CONTINUE, "sessions.continue");
        assert_eq!(method::HOOK_PERMISSION, "hook.permission");
        assert_eq!(method::HOSTS_CHECK, "hosts.check");
        assert_eq!(method::RUN_RESTART, "restart");
        assert_eq!(method::RUN_STOP, "stop");
    }
}
