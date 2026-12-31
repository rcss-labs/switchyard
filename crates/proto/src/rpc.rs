//! JSON-RPC 2.0 envelope, method names and request parameters.
//! Framing: one JSON object per line (LF), UTF-8.

use crate::model::*;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
        Self::failure(
            id,
            RpcError {
                code,
                message: message.into(),
                data: None,
            },
        )
    }

    pub fn failure(id: Option<u64>, error: RpcError) -> Self {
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
    /// What a program needs to act on the error, when the method documents it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

pub mod error_code {
    pub const PARSE: i64 = -32700;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL: i64 = -32603;
    pub const NOT_FOUND: i64 = -32001;
    pub const CREDENTIALS_UNAVAILABLE: i64 = -32004;
    pub const CONFLICT: i64 = -32005;
    /// `sessions.answer`: that question is not open any more.
    pub const QUESTION_GONE: i64 = -32009;
    /// `sessions.answer`: no hook of the agent waits; only its terminal can take the answer.
    pub const NO_WAITING_HOOK: i64 = -32010;
    /// A connector: the service or Core does not accept what was entered; `data` is
    /// `{field, reason}`.
    pub const CONNECTOR_REFUSED: i64 = -32011;
    /// A connector: the service cannot be reached.
    pub const CONNECTOR_UNREACHABLE: i64 = -32012;
    /// `logs.lines`, `logs.give`: the file was read anew since the `generation` that was sent.
    pub const LOG_REPLACED: i64 = -32013;
    /// `sessions.answer`, `hook.answer`: a process of an agent made a call that is not its own.
    pub const CALLER_REFUSED: i64 = -32014;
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
    InboxChanged {
        unseen: u32,
    },
    HostChanged(Host),
    /// Sent to the connections that called `terminals.register`: create a terminal for this
    /// session (shown or not) and run `yard run <session_id>` in it.
    TerminalWanted {
        session_id: String,
    },
    /// Files that two agents change: the list or a card changed; clients re-list.
    CollisionsChanged {},
    /// At most every 30 seconds.
    LimitsChanged(crate::watch::Limits),
    /// The client with this `client_id` is asked to type `steps` into the terminal of this agent,
    /// and answers with `terminals.typed`. It types only when nothing can stand in the prompt
    /// line (docs/api.md, "Limits").
    TerminalType {
        /// Named in the answer.
        type_id: String,
        /// When the agent last took a message. Absent: not known, so any input of the owner
        /// since the terminal started counts.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        submitted_at: Option<DateTime<Utc>>,
        session_id: String,
        client_id: String,
        steps: Vec<Step>,
        reason: String,
    },
    /// The servers of an agent, or the state or key of one, changed; clients that show them
    /// call `servers.list` again.
    ServersChanged {
        session_id: String,
    },
    /// A connection saved in Settings changed; clients that show them call `saved_servers.list`
    /// again.
    SavedServersChanged {},
    /// An entry of `connectors.list` changed; clients re-list.
    ConnectorsChanged {},
    /// Skills, plugins or marketplaces changed; clients re-list.
    ExtensionsChanged {},
    /// The colour of a project was set or removed; clients re-list with `projects.list`.
    ProjectsChanged {},
    /// A template was saved, deleted or moved; clients re-list with `templates.list`.
    TemplatesChanged {},
    /// A routine, its proposal or a run of it changed; clients re-list with `routines.list`.
    RoutinesChanged {},
    /// A chosen Jira board was read or a ticket sent from it moved on; clients that show it call
    /// `boards.list` again.
    BoardsChanged {
        id: u64,
    },
    /// The updater moved on: found a release, made progress, or failed.
    UpdateChanged(UpdateStatus),
    /// The pull request of an agent was found, changed or forgotten.
    PullRequestChanged(Box<crate::pulls::PullView>),
    /// The search index moved on.
    SearchIndexChanged(crate::search::SearchStatus),
    /// The check of an inbox item moved on.
    TicketCheckChanged(Box<crate::ready::TicketCheck>),
    /// At most once in 2 seconds; a client then calls `plan.get`.
    PlanChanged {},
    /// A tunnel changed; at most once a second.
    TunnelsChanged {},
    /// An open log was read further or changed; at most twice a second, and once at the end.
    LogChanged {
        file: Box<crate::logs::LogFile>,
    },
    /// The same for the search of a filter.
    LogFilterChanged {
        id: String,
        filter: Box<crate::logs::LogFilter>,
    },
    /// The old copies changed; without `copies` only the job moved.
    CopiesChanged(Box<crate::copies::Copies>),
    /// The list of a project changed; clients that show it re-list with `teach.list`.
    TeachChanged {
        project: String,
        /// How many entries wait for the owner.
        open: u32,
    },
    /// Clients that show the branches call `branches.list` again.
    BranchesChanged {},
    /// A computer answered after `running.list` did; clients that show it list again.
    RunningChanged {},
    /// The tools of an agent are read; clients that show them call `sessions.toolbox` again.
    ToolboxChanged {
        session_id: String,
    },
    BundleChanged {
        session_id: String,
        bundle: Box<crate::bundle::Bundle>,
    },
    // Calendar and held notifications
    /// Clients call `calendar.accounts` and `calendar.now` again.
    CalendarChanged {},
    /// Clients call `hold.get` again.
    HoldChanged {},
    /// Something to show as a native notification.
    Notice {
        kind: NoticeKind,
        title: String,
        body: String,
        session_id: Option<String>,
        /// The connector a `connector_refused` notice is about.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connector: Option<String>,
        /// The question a `waiting_on_you` notice is about, when one is open: the one the
        /// session shows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        question_id: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    /// A session starts to wait for the owner: the title is its name, the body what it asks.
    WaitingOnYou,
    AgentFinished,
    AgentFailed,
    /// A stored credential could not be read: the title names it, the body says why.
    CredentialUnavailable,
    UpdateAvailable,
    /// A source's login is no longer accepted.
    ConnectorRefused,
    /// Checks of the pull request failed; once for each commit.
    PullRequestChecks,
    /// A review arrived.
    PullRequestReview,
    PullRequestReady,
    PullRequestMerged,
    /// An agent seems to go in circles; once in a turn.
    AgentInCircles,
    /// Two agents changed the same lines of a file; once for a pair and file.
    AgentsSameFile,
    /// A limit will be full soon, or is nearly full.
    LimitNear,
    LimitReached,
    /// Switchyard continued agents after a limit had reset.
    LimitContinued,
    /// The limit of a stopped agent is over, and nothing was typed: it waits for the owner.
    LimitWaits,
    /// An agent opened another one: the title names both, the session is the new one.
    AgentOpened,
    /// An agent's own connection to a server needs the owner: the title is the session's name.
    ServerNeedsYou,
    // Calendar and held notifications
    /// A meeting begins soon and agents wait for the owner.
    MeetingSoon,
    /// An agent proposes a routine: the title is the routine's name, the session is that agent's.
    RoutineProposed,
    /// The one notification after a hold.
    HoldSummary,
}

/// Core watches for circles: `Session.circles`, `sessions.circles`, `sessions.tell`.
pub const CAPABILITY_CIRCLES: &str = "circles";
/// Core has `collisions.*` and `sessions.tell`.
pub const CAPABILITY_COLLISIONS: &str = "collisions";
/// Core has `limits.get` and `sessions.tell`.
pub const CAPABILITY_LIMITS: &str = "limits";

/// `terminal_type.reason`: the limit has reset.
pub const TYPE_LIMIT_RESET: &str = "limit_reset";
/// `terminal_type.reason`: the agent is finishing its turn, then its engine is switched.
pub const TYPE_WIND_DOWN: &str = "wind_down";
/// `terminal_type.reason`: the steps are empty: the app only answers.
pub const TYPE_CHECK_EMPTY: &str = "check_empty";

/// In `capabilities` of `system.ping`: Core has `pulls.*`.
pub const CAPABILITY_PULLS: &str = "pulls";
/// Core has `search.*`.
pub const CAPABILITY_SEARCH: &str = "search";

/// Core has `sessions.progress` and `Session.progress`.
pub const CAPABILITY_PROGRESS: &str = "progress";
/// Core has `inbox.ready`.
pub const CAPABILITY_TICKET_CHECK: &str = "ticket_check";
/// Core has `teach.*`.
pub const CAPABILITY_TEACH: &str = "teach";
/// Core takes files: `CreateSession.attachments` and `sessions.attach`.
pub const CAPABILITY_ATTACHMENTS: &str = "attachments";
/// `copies.*`, the event `copies_changed` and `Session.copy_removed_at`.
pub const CAPABILITY_COPIES: &str = "copies";

/// `plan.*`, the event `plan_changed` and the setting `plan_reports`.
pub const CAPABILITY_PLAN: &str = "plan";

// The six instruments of 0.1.15 on what an agent has, sees and leaves behind.
/// `branches.*` and the event `branches_changed`.
pub const CAPABILITY_BRANCHES: &str = "branches";
/// `sessions.files` and `Session.files`.
pub const CAPABILITY_FILES_SEEN: &str = "files_seen";
/// `sessions.toolbox`, `agents.refresh_path` and the event `toolbox_changed`.
pub const CAPABILITY_TOOLBOX: &str = "toolbox";
/// `running.*` and `Session.running`.
pub const CAPABILITY_RUNNING: &str = "running";
/// `bundles.*`, `CreateSession.bundles` and the event `bundle_changed`.
pub const CAPABILITY_BUNDLES: &str = "bundles";
/// `sessions.account`, `accounts.preview` and `Session.account`.
pub const CAPABILITY_ACCOUNT: &str = "account";

/// `timeline.get`.
pub const CAPABILITY_TIMELINE: &str = "timeline";
/// `tunnels.*` and the event `tunnels_changed`.
pub const CAPABILITY_TUNNELS: &str = "tunnels";
/// `logs.*` and the events `log_changed` and `log_filter_changed`.
pub const CAPABILITY_LOGS: &str = "logs";
/// The connectors `yumdrake` and `yumdrake_agents`, and `agents.open` and `agents.list`.
pub const CAPABILITY_YUMDRAKE: &str = "yumdrake";
/// The connector `aws`, `aws.profiles` and the setting `aws`.
pub const CAPABILITY_AWS_INBOX: &str = "aws_inbox";
/// `servers.*`, the event `servers_changed` and the notice `server_needs_you`.
pub const CAPABILITY_SERVERS: &str = "servers";
/// `saved_servers.*`, the event `saved_servers_changed` and `Server.saved`.
pub const CAPABILITY_SAVED_SERVERS: &str = "saved_servers";
// Calendar and held notifications
/// `calendar.*`, the setting `calendar` and the event `calendar_changed`.
pub const CAPABILITY_CALENDAR: &str = "calendar";
/// `hold.*` and the event `hold_changed`.
pub const CAPABILITY_HOLD: &str = "hold";
/// Databases among an agent's servers (`docs/api.md`, "Databases").
pub const CAPABILITY_DATABASES: &str = "databases";
/// The kind `opencode` and `agents.kinds`.
pub const CAPABILITY_AGENT_OPENCODE: &str = "agent_opencode";
/// `telemetry.*` and the setting `telemetry`.
pub const CAPABILITY_TELEMETRY: &str = "telemetry";
/// Core has `sessions.switch_*`, `sessions.conversation` and `sessions.on_limit`, and
/// `Session.engines`, `Session.switching` and `Session.on_limit`.
pub const CAPABILITY_ENGINE_SWITCH: &str = "engine_switch";

pub mod method {
    pub const SERVERS_LIST: &str = "servers.list";
    pub const SERVERS_SAVE: &str = "servers.save";
    pub const SERVERS_REMOVE: &str = "servers.remove";
    pub const SERVERS_ACCEPT_KEY: &str = "servers.accept_key";
    pub const SERVERS_TRY: &str = "servers.try";
    pub const SERVERS_OPEN: &str = "servers.open";
    /// The last three, with `servers.list`, are what `yard` asks.
    pub const SERVERS_SECRET: &str = "servers.secret";
    pub const SERVERS_HOST_KEY: &str = "servers.host_key";
    pub const SERVERS_RESULT: &str = "servers.result";

    /// The connections saved in Settings. Each answers with the whole list, as `servers.*` does.
    pub const SAVED_SERVERS_LIST: &str = "saved_servers.list";
    pub const SAVED_SERVERS_SAVE: &str = "saved_servers.save";
    pub const SAVED_SERVERS_REMOVE: &str = "saved_servers.remove";
    pub const SAVED_SERVERS_ACCEPT_KEY: &str = "saved_servers.accept_key";
    pub const SAVED_SERVERS_TRY: &str = "saved_servers.try";

    pub const TELEMETRY_STATUS: &str = "telemetry.status";
    pub const TELEMETRY_PREVIEW: &str = "telemetry.preview";
    pub const TELEMETRY_TEST: &str = "telemetry.test";

    pub const TIMELINE_GET: &str = "timeline.get";

    pub const TUNNELS_LIST: &str = "tunnels.list";
    pub const TUNNELS_OPEN: &str = "tunnels.open";
    pub const TUNNELS_CLOSE: &str = "tunnels.close";
    pub const TUNNELS_FORGET: &str = "tunnels.forget";

    pub const LOGS_OPEN: &str = "logs.open";
    pub const LOGS_GET: &str = "logs.get";
    pub const LOGS_LINES: &str = "logs.lines";
    pub const LOGS_FILTER: &str = "logs.filter";
    pub const LOGS_AT: &str = "logs.at";
    pub const LOGS_GIVE: &str = "logs.give";
    pub const LOGS_CLOSE: &str = "logs.close";

    pub const SYSTEM_PING: &str = "system.ping";
    pub const EVENTS_SUBSCRIBE: &str = "events.subscribe";
    pub const SESSIONS_LIST: &str = "sessions.list";
    pub const SESSIONS_GET: &str = "sessions.get";
    pub const SESSIONS_CREATE: &str = "sessions.create";
    pub const SESSIONS_ATTACH_COMMAND: &str = "sessions.attach_command";
    pub const SESSIONS_RETRY: &str = "sessions.retry";
    pub const SESSIONS_FINISH: &str = "sessions.finish";
    pub const SESSIONS_GRADUATE: &str = "sessions.graduate";
    pub const SESSIONS_DISCARD: &str = "sessions.discard";
    pub const SESSIONS_REMOVE: &str = "sessions.remove";
    pub const SESSIONS_LINK_SOURCE: &str = "sessions.link_source";
    pub const SESSIONS_PIN: &str = "sessions.pin";
    pub const PROJECTS_LIST: &str = "projects.list";
    pub const PROJECTS_SET_COLOR: &str = "projects.set_color";
    pub const SESSIONS_BRIEF: &str = "sessions.brief";
    pub const SESSIONS_DIFF: &str = "sessions.diff";
    pub const SESSIONS_RULES: &str = "sessions.rules";
    pub const SESSIONS_WORKERS: &str = "sessions.workers";
    pub const SESSIONS_WORKER: &str = "sessions.worker";
    pub const HOOK_EVENT: &str = "hook.event";
    pub const HOOK_ANSWER: &str = "hook.answer";
    pub const HOOK_STATUS_LINE: &str = "hook.status_line";
    pub const SESSIONS_TELL: &str = "sessions.tell";
    pub const SESSIONS_SWITCH_OPTIONS: &str = "sessions.switch_options";
    pub const SESSIONS_SWITCH_ENGINE: &str = "sessions.switch_engine";
    pub const SESSIONS_SWITCH_CANCEL: &str = "sessions.switch_cancel";
    pub const SESSIONS_CONVERSATION: &str = "sessions.conversation";
    pub const SESSIONS_ON_LIMIT: &str = "sessions.on_limit";
    pub const SESSIONS_CIRCLES: &str = "sessions.circles";
    pub const SESSIONS_CIRCLES_QUIET: &str = "sessions.circles_quiet";
    pub const COLLISIONS_LIST: &str = "collisions.list";
    pub const COLLISIONS_DIFF: &str = "collisions.diff";
    pub const COLLISIONS_QUIET: &str = "collisions.quiet";
    pub const COLLISIONS_NOTES: &str = "collisions.notes";
    pub const LIMITS_GET: &str = "limits.get";

    pub const PLAN_GET: &str = "plan.get";
    /// "Mark as seen", and when the screen is left.
    pub const PLAN_SEEN: &str = "plan.seen";
    /// What `yard plan set` calls.
    pub const PLAN_REPORT: &str = "plan.report";
    pub const PLAN_STEP: &str = "plan.step";
    /// The agent's own stated plan, for `yard plan show`.
    pub const PLAN_SHOW: &str = "plan.show";
    /// The message that asks an agent for its plan.
    pub const PLAN_ASK: &str = "plan.ask";
    pub const PLAN_EDIT: &str = "plan.edit";

    pub const SESSIONS_ANSWER: &str = "sessions.answer";
    /// What `yard new` and `yard list` call inside an agent.
    pub const AGENTS_OPEN: &str = "agents.open";
    pub const AGENTS_LIST: &str = "agents.list";
    pub const CREDS_AWS: &str = "creds.aws";
    pub const CREDS_GIT: &str = "creds.git";
    pub const AWS_PROFILES: &str = "aws.profiles";
    pub const INBOX_LIST: &str = "inbox.list";
    /// Marks the item seen, reads it whole from its source and answers it with `detail`.
    pub const INBOX_OPEN: &str = "inbox.open";
    /// Reads the conversation of a Slack item again and has it summarized again.
    pub const INBOX_DIGEST: &str = "inbox.digest";
    /// Does one of the item's `detail.actions` at its source.
    pub const INBOX_ACT: &str = "inbox.act";
    /// Searches the people a ticket can be assigned to.
    pub const INBOX_PEOPLE: &str = "inbox.people";
    /// Writes a comment for the owner to read and send; it sends nothing.
    pub const INBOX_DRAFT_COMMENT: &str = "inbox.draft_comment";
    pub const INBOX_REFRESH: &str = "inbox.refresh";
    pub const TEMPLATES_LIST: &str = "templates.list";
    pub const TEMPLATES_SAVE: &str = "templates.save";
    pub const TEMPLATES_DELETE: &str = "templates.delete";
    pub const TEMPLATES_SORT: &str = "templates.sort";
    /// A template made of a session's settings and first message; it is not saved.
    pub const TEMPLATES_FROM_SESSION: &str = "templates.from_session";
    pub const BOARDS_AVAILABLE: &str = "boards.available";
    pub const BOARDS_LIST: &str = "boards.list";
    pub const BOARDS_REFRESH: &str = "boards.refresh";
    pub const BOARDS_STATUSES: &str = "boards.statuses";
    pub const BOARDS_SEND: &str = "boards.send";
    pub const BOARDS_RETRY: &str = "boards.retry";
    pub const BOARDS_REMOVE: &str = "boards.remove";
    pub const BOARDS_MOVE: &str = "boards.move";
    pub const INBOX_MARK_SEEN: &str = "inbox.mark_seen";
    pub const INBOX_DISMISS: &str = "inbox.dismiss";
    pub const INBOX_DISMISS_MANY: &str = "inbox.dismiss_many";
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
    pub const CONNECTORS_CONNECT: &str = "connectors.connect";
    pub const CONNECTORS_CHECK: &str = "connectors.check";
    pub const CONNECTORS_DISCONNECT: &str = "connectors.disconnect";
    pub const CONNECTORS_TEST_QUERY: &str = "connectors.test_query";
    pub const AGENTS_PROGRAMS: &str = "agents.programs";
    pub const AGENTS_KINDS: &str = "agents.kinds";
    pub const UPDATES_STATUS: &str = "updates.status";
    pub const UPDATES_CHECK: &str = "updates.check";
    pub const UPDATES_INSTALL: &str = "updates.install";
    pub const RUNS_CLAIM: &str = "runs.claim";
    pub const RUNS_STARTED: &str = "runs.started";
    pub const RUNS_EXITED: &str = "runs.exited";
    pub const RUNS_ADOPT: &str = "runs.adopt";
    pub const RUNS_STOP_ALL: &str = "runs.stop_all";
    pub const TERMINALS_REGISTER: &str = "terminals.register";
    /// The answer to the event `terminal_type`.
    pub const TERMINALS_TYPED: &str = "terminals.typed";
    pub const SESSIONS_CONTINUE: &str = "sessions.continue";
    pub const HOSTS_CHECK: &str = "hosts.check";
    pub const WORKSPACE_SUGGEST: &str = "workspace.suggest";
    pub const PULLS_GET: &str = "pulls.get";
    pub const PULLS_SET_URL: &str = "pulls.set_url";
    pub const PULLS_LOG: &str = "pulls.log";
    pub const PULLS_SEND: &str = "pulls.send";
    pub const PULLS_READY: &str = "pulls.ready";
    pub const PULLS_MERGE: &str = "pulls.merge";
    pub const SEARCH_QUERY: &str = "search.query";
    pub const SEARCH_CONVERSATION: &str = "search.conversation";
    pub const SEARCH_CONTINUE: &str = "search.continue";
    pub const SEARCH_STATUS: &str = "search.status";
    pub const SEARCH_REBUILD: &str = "search.rebuild";
    pub const SESSIONS_PROGRESS: &str = "sessions.progress";
    pub const INBOX_READY: &str = "inbox.ready";
    pub const TEACH_LIST: &str = "teach.list";
    pub const TEACH_LOOK: &str = "teach.look";
    pub const TEACH_ADD: &str = "teach.add";
    pub const TEACH_REFUSE: &str = "teach.refuse";
    pub const SESSIONS_ATTACH: &str = "sessions.attach";
    pub const COPIES_LIST: &str = "copies.list";
    pub const COPIES_FREE: &str = "copies.free";
    pub const COPIES_STOP: &str = "copies.stop";
    pub const COPIES_RESTORE: &str = "copies.restore";
    pub const COPIES_BUILD_NAMES: &str = "copies.build_names";

    pub const BRANCHES_LIST: &str = "branches.list";
    pub const BRANCHES_FETCH: &str = "branches.fetch";
    pub const SESSIONS_FILES: &str = "sessions.files";
    pub const SESSIONS_TOOLBOX: &str = "sessions.toolbox";
    pub const AGENTS_REFRESH_PATH: &str = "agents.refresh_path";
    pub const RUNNING_LIST: &str = "running.list";
    pub const RUNNING_STOP: &str = "running.stop";
    pub const BUNDLES_ADD: &str = "bundles.add";
    pub const BUNDLES_FROM_TICKET: &str = "bundles.from_ticket";
    pub const BUNDLES_LIST: &str = "bundles.list";
    pub const BUNDLES_CANCEL: &str = "bundles.cancel";
    pub const BUNDLES_REMOVE: &str = "bundles.remove";
    pub const BUNDLES_TOLD: &str = "bundles.told";
    pub const SESSIONS_ACCOUNT: &str = "sessions.account";
    pub const ACCOUNTS_PREVIEW: &str = "accounts.preview";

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

/// `terminals.typed`: what the app did with a `terminal_type` it got.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalTyped {
    pub type_id: String,
    pub typed: bool,
    /// Why not: `owner_input`, `no_mark`, `no_terminal` or `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `TerminalTyped.reason`: the owner pressed a key or pasted since the last message.
pub const NOT_TYPED_OWNER_INPUT: &str = "owner_input";
/// The session shows no `limit_stop` any more.
pub const NOT_TYPED_NO_MARK: &str = "no_mark";
pub const NOT_TYPED_NO_TERMINAL: &str = "no_terminal";
pub const NOT_TYPED_FAILED: &str = "failed";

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
    /// The names of the model providers that are connected; only for a CLI that has several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub providers: Option<Vec<String>>,
    /// The version is older than Switchyard works with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub too_old: Option<bool>,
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
    pub host: Option<String>,
    #[serde(default)]
    pub first_prompt: Option<String>,
    /// Claude only: let the owner follow and steer this agent from claude.ai or the Claude app.
    /// Absent: the setting `remote_control`. Ignored for Codex, which cannot do it for one agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_control: Option<bool>,
    /// Files to give the agent with its first message: absolute paths on Core's computer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    /// Log bundles to unpack for the agent before its first message (`bundles.add`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bundles: Vec<String>,
}

/// `agents.open`: an agent opens another one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenAgent {
    /// The session that asks.
    pub opener: String,
    #[serde(flatten)]
    pub session: CreateSession,
}

/// `agents.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListAgents {
    /// The session that asks.
    pub opener: String,
}

/// `inbox.act`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxAct {
    pub id: String,
    /// The `id` of one of the item's actions.
    pub action: String,
    /// The text, the chosen option or the person, as the action's `input` asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// The comment or reply is the question of `inbox.ready`; Core remembers that it was asked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asks: bool,
}

/// `inbox.people`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxPeople {
    pub id: String,
    #[serde(default)]
    pub query: String,
}

/// `templates.save`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveTemplate {
    pub template: Template,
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

/// The environment variable that carries the run id of a launch to its CLI and its hooks.
pub const RUN_ID_VARIABLE: &str = "SWITCHYARD_RUN_ID";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HookEvent {
    pub session_id: String,
    /// The CLI's own event name, e.g. `Stop`, `Notification`, `PostToolUse`.
    pub event: String,
    #[serde(default)]
    pub payload: Value,
    /// The run of the CLI that reports it, from [`RUN_ID_VARIABLE`]. Left out when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

/// `hook.answer`: the waiting part of an agent's permission hook asks for the owner's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookAnswer {
    pub session_id: String,
    pub question_id: String,
    /// The hook was ended: the question is over.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub over: bool,
}

/// What `hook.answer` gives a kind that is answered by API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookReply {
    pub reply: PermissionReply,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionReply {
    Once,
    Reject,
}

/// `sessions.answer`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnswerQuestion {
    pub id: String,
    /// Null for a turn that ended without a question.
    #[serde(default)]
    pub question_id: Option<String>,
    pub answer: Answer,
}

/// The owner's answer. `Debug` output can hold what the owner typed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Yes {
        /// `auto`, for a plan only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
    },
    No {},
    /// The answer to each question, by its text.
    Choices(std::collections::BTreeMap<String, String>),
    Text(String),
    /// The owner answered in the agent's terminal.
    InTerminal {},
}

/// What the app types into the agent's terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// `y`, `escape` or `enter`.
    Key(String),
    /// A bracketed paste.
    Paste(String),
    /// `prompt`: wait until the agent's prompt is back.
    Wait(String),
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
        let old = json!({"poll_interval_seconds": 300});
        let settings: Settings = serde_json::from_value(old).unwrap();
        assert!(settings.suggest_workspace);
        assert_eq!(settings.poll_interval_seconds, 300);
    }

    /// The one place for this default is `Settings::default`.
    #[test]
    fn step_lists_is_on_at_first() {
        let stored_before: Settings = serde_json::from_value(json!({})).unwrap();
        assert!(stored_before.step_lists);
        assert!(stored_before.ticket_check);
        assert!(stored_before.teach_suggestions);
        let off: Settings = serde_json::from_value(json!({"step_lists": false})).unwrap();
        assert!(!off.step_lists);
    }

    #[test]
    fn what_an_agent_asks_for_reads_like_a_new_session_with_its_opener() {
        let asked: OpenAgent = serde_json::from_value(json!({
            "opener": "s1", "name": "Fix orders", "workspace": {"kind": "scratch"}
        }))
        .unwrap();
        assert_eq!(asked.opener, "s1");
        assert_eq!(asked.session.name.as_deref(), Some("Fix orders"));
        assert_eq!(asked.session.workspace, WorkspaceRequest::Scratch);
    }

    #[test]
    fn settings_from_before_yumdrake_load_with_no_server_and_agents_told() {
        let old: crate::model::Settings = serde_json::from_value(json!({})).unwrap();
        assert_eq!(
            (old.yumdrake_url.as_str(), old.teach_open_agents),
            ("", true)
        );
        assert_eq!(json!(crate::model::SourceKind::Yumdrake), json!("yumdrake"));
        assert_eq!(json!(NoticeKind::AgentOpened), json!("agent_opened"));
    }

    #[test]
    fn aws_settings_from_an_older_core_have_defaults() {
        use crate::model::{AwsSettings, Settings};
        let old: Settings = serde_json::from_value(json!({})).unwrap();
        let defaults = AwsSettings {
            regions: Vec::new(),
            alarms: true,
            tag_key: String::new(),
            tag_value: String::new(),
            costs: true,
            cost_profiles: Vec::new(),
            cost_min_usd: 5.0,
            profiles: Vec::new(),
        };
        assert_eq!(old.aws, defaults);
        let partly: Settings =
            serde_json::from_value(json!({"aws": {"tag_key": "switchyard"}})).unwrap();
        assert_eq!(
            partly.aws,
            AwsSettings {
                tag_key: "switchyard".into(),
                ..defaults
            }
        );
    }

    #[test]
    fn an_aws_profiles_answer_reads_as_the_fixture() {
        use crate::model::{AwsProfile, AwsProfiles};
        let text = include_str!("../tests/fixtures/aws_profiles.json");
        let answer: AwsProfiles = serde_json::from_str(text).unwrap();
        assert_eq!(answer.profiles.len(), 4);
        assert_eq!(
            answer.profiles[1],
            AwsProfile {
                name: "staging".into(),
                account_id: "222222222222".into(),
                region: Some("eu-central-1".into()),
                on: true,
                same_as: None,
                problem: Some("The SSO login is expired.".into()),
                command: Some("aws sso login --profile staging".into()),
            }
        );
        assert_eq!(answer.profiles[2].same_as.as_deref(), Some("production"));
        assert_eq!(answer.profiles[3].region, None);
        assert_eq!(answer.regions, ["eu-west-1", "eu-central-1", "us-east-1"]);
        assert_eq!(
            (answer.round_seconds, answer.cost_per_month_usd),
            (120, 0.6)
        );
        assert_eq!(
            answer.next_cost_check,
            Some("2026-12-26T09:10:00Z".parse().unwrap())
        );
        // Nothing of it is lost or added on the way back.
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            serde_json::from_str::<serde_json::Value>(text).unwrap()
        );
    }

    #[test]
    fn aws_is_a_source_kind_on_the_wire() {
        use crate::model::{ConnectorStatus, SourceKind};
        assert_eq!(json!(SourceKind::Aws), json!("aws"));
        assert_eq!(method::AWS_PROFILES, "aws.profiles");
        assert_eq!(CAPABILITY_AWS_INBOX, "aws_inbox");
        let entry: ConnectorStatus = serde_json::from_value(
            json!({"name": "aws", "is_set": true, "command": "aws sso login --profile a"}),
        )
        .unwrap();
        assert_eq!(entry.command.as_deref(), Some("aws sso login --profile a"));
    }

    #[test]
    fn plan_reports_is_on_at_first() {
        let stored_before: Settings = serde_json::from_value(json!({})).unwrap();
        assert!(stored_before.plan_reports);
    }

    #[test]
    fn create_session_accepts_the_minimal_scratch_request() {
        let parsed: CreateSession =
            serde_json::from_value(json!({"workspace": {"kind": "scratch"}})).unwrap();
        assert_eq!(parsed.workspace, WorkspaceRequest::Scratch);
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
        assert_eq!(method::HOSTS_CHECK, "hosts.check");
        assert_eq!(method::RUN_RESTART, "restart");
        assert_eq!(method::RUN_STOP, "stop");
    }
}
