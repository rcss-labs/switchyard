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
    /// Folders to open for this session from the start (local sessions only): writes there count
    /// as inside the workspace. Places that may never be opened are refused (-32602).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_folders: Vec<String>,
}

/// `updates.install`: the version the owner saw and agreed to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstallUpdate {
    pub version: String,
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
    /// Claude is about to show its own permission prompt for this call and asks whether it has to
    /// (its `PermissionRequest` hook). The answer changes nothing and asks the owner nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub permission_request: bool,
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
    /// Answer to `permission_request`: all this call writes lies in folders the owner opened.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_opened_folder: bool,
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
