//! Entities from section 5 of the design document.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Declares a snake_case string enum that is comparable, hashable and serializable.
macro_rules! wire_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($(#[$vmeta])* $variant),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];
        }
    };
}

wire_enum!(SourceKind {
    Jira,
    Github,
    Slack,
    /// The owner's own failed runs.
    Yumdrake,
    /// Firing CloudWatch alarms and unusual costs.
    Aws
});
wire_enum!(AgentKind {
    Claude,
    Codex,
    Opencode
});
wire_enum!(WorkspaceKind {
    Worktree,
    Folder,
    Scratch
});
wire_enum!(SessionState {
    Preparing,
    WaitingOnMe,
    /// `planning` is how version 0.1.4 and older stored an agent that made its plan first.
    #[serde(alias = "planning")]
    Running,
    Review,
    Done,
    Failed
});
wire_enum!(
    /// Why a session is in `WaitingOnMe`.
    ///
    /// `Terminal`: the CLI is asking something in its terminal (a permission, its trust dialog, a
    /// login, an update notice); the owner answers it there.
    /// `Interrupted`: the agent was stopped in the middle of a turn and waits for Continue.
    WaitingReason {
        /// The other names are reasons that version 0.1.4 and older stored.
        #[serde(
            alias = "plan_ready",
            alias = "approval",
            alias = "credentials_unavailable"
        )]
        Question,
        Terminal,
        Interrupted
    }
);
wire_enum!(
    /// What is running the agent's CLI (docs/direct-terminal.md, section 2).
    TerminalStatus {
        /// No run, and none is wanted (ended, failed, finished, or not started yet).
        None,
        /// A launch is offered and waits for a terminal to claim it.
        Wanted,
        /// A run is live in the terminal of a registered host client (`terminals.register`).
        Live,
        /// A run is live in a terminal that is not a registered client's: `yard run` or
        /// `yard attach` in the owner's own terminal.
        Elsewhere
    }
);
#[allow(clippy::derivable_impls)] // the enum is declared by `wire_enum!`, which cannot mark a default
impl Default for TerminalStatus {
    fn default() -> Self {
        TerminalStatus::None
    }
}
wire_enum!(
    /// How the process started by a `Launch` is reached.
    LaunchKind {
        /// `argv` is the agent CLI, started with `env` in `cwd`.
        Local,
        /// `argv` is an `ssh -tt` command to the host; it carries no secret.
        Ssh
    }
);
wire_enum!(
    /// Why a run ended, as reported by `yard run`.
    ExitCause {
        /// The CLI ended by itself (exit code or signal).
        Exited,
        /// The terminal went away (SIGHUP) and `yard run` stopped the CLI.
        TerminalClosed,
        /// Core asked `yard run` to stop (`stop`), or it got SIGTERM.
        Stopped,
        /// Core asked for a restart: `yard run` claims the next launch in the same terminal.
        Restart,
        /// The ssh connection to a remote host ended.
        Connection
    }
);
wire_enum!(
    /// Why an agent's run ended without the agent being finished (`Session.interruption`).
    InterruptionCause {
        AppQuit,
        TerminalClosed,
        Connection,
        CoreLost,
        Update,
        Unknown
    }
);
wire_enum!(
    /// Why `runs.stop_all` is asked.
    StopReason { AppQuit, Update }
);

wire_enum!(CredentialKind {
    AwsRole,
    OnePassword,
    Keychain,
    Kwallet,
    SecretService,
    Env,
    AwsSecretsManager
});
wire_enum!(
    /// `NeedsUpdate`: the Runner there is too old for this Core; nothing is sent to it.
    HostStatus {
        Connected,
        Connecting,
        Disconnected,
        NeedsUpdate
    }
);
wire_enum!(ExtensionKind { Plugin, Skill });
wire_enum!(
    /// Where an extension comes from. `Plugin` means it is part of a plugin.
    ExtensionScope {
        User,
        Project,
        Local,
        Plugin,
        Builtin
    }
);
wire_enum!(NoteKind {
    Plan,
    Decision,
    Summary
});
wire_enum!(RuleScope {
    Global,
    Repo,
    Folder
});
// The colours a project can have. Orange, teal and red are not among them: they mean something.
wire_enum!(ProjectColor {
    Blue,
    Purple,
    Pink,
    Yellow,
    Green,
    Brown,
    Indigo,
    Grey
});

/// A project with a colour, as `projects.list` gives it. `path` is a session's `repo_path`; `""`
/// is Scratch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub path: String,
    pub color: ProjectColor,
}

wire_enum!(WorkerKind {
    Main,
    Subagent,
    Command
});
wire_enum!(WorkerState {
    Running,
    Waiting,
    Done,
    Failed,
    Stopped
});

/// Name of the implicit local host.
pub const LOCAL_HOST: &str = "local";

/// One box of the workers diagram: the agent (`main`), a subagent or a background command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worker {
    pub id: String,
    /// Null for `main`.
    pub parent: Option<String>,
    pub kind: WorkerKind,
    pub title: String,
    pub role: Option<String>,
    pub model: Option<String>,
    pub state: WorkerState,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    /// What it does now, on one line.
    pub activity: Option<String>,
}

/// Result of `sessions.workers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workers {
    /// False when the CLI's logs were not understood.
    pub supported: bool,
    pub workers: Vec<Worker>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerStep {
    pub at: Option<DateTime<Utc>>,
    pub text: String,
}

/// Result of `sessions.worker`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerDetail {
    pub task: Option<String>,
    /// The newest 30, oldest first.
    pub steps: Vec<WorkerStep>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceItem {
    pub id: String,
    pub source: SourceKind,
    pub external_id: String,
    pub url: String,
    pub title: String,
    pub body: String,
    pub status: String,
    pub seen: bool,
    pub dismissed: bool,
    /// What changed since the item was last seen.
    #[serde(default)]
    pub changes: Vec<String>,
    /// Session already working on this item.
    #[serde(default)]
    pub session_id: Option<String>,
    pub updated_at: DateTime<Utc>,
    /// The item laid out as at its source; `None` until it was read whole (`inbox.open`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<ItemDetail>,
}

/// How an item is shown. Core decides what is in it and in which order; an app only draws it.
/// Every text comes from outside: `markdown` fields are Markdown without HTML, all others are plain.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemDetail {
    /// "Task", "Pull request", "Message".
    pub type_label: String,
    /// One line below the title: "dana wants to merge fix/retry into main".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    pub chips: Vec<ItemChip>,
    pub facts: Vec<ItemFact>,
    pub sections: Vec<ItemSection>,
    /// What of the item was read: the head commit of a pull request, which a review names.
    /// Only Core reads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// What the owner can do to the item right here (`inbox.act`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ItemAction>,
    /// The summary of a Slack conversation; `None` for the other sources.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<Digest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<DateTime<Utc>>,
}

/// One thing the owner can do to an item. Core lists only what can work.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemAction {
    /// The `action` of `inbox.act`: "status", "assign", "comment", "approve", "request_changes",
    /// "ready", "close", "reopen", "assign_me", "reply" or "done".
    pub id: String,
    /// "Status", "Approve".
    pub label: String,
    /// What the app asks for before it calls `inbox.act`.
    pub input: ActionInput,
    /// The choices of `choice`, and the ready entries above the search of `person`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ActionOption>,
    /// Why it cannot be done, in words. The app shows the action disabled with them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionInput {
    /// A button.
    #[default]
    None,
    /// A text, which may not be empty.
    Text,
    /// A button with a text that may be left empty.
    OptionalText,
    /// One of `options`.
    Choice,
    /// One of `options`, or a person found with `inbox.people`.
    Person,
    /// One this version does not know: the app leaves the action out.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActionOption {
    /// The `value` of `inbox.act`.
    pub value: String,
    pub label: String,
    /// It cannot be done here: the app opens this address instead of calling `inbox.act`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Somebody a ticket can be assigned to.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub id: String,
    pub name: String,
}

/// Result of `inbox.draft_comment`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CommentDraft {
    pub text: String,
}

/// A way to start an agent that is used again and again (`templates.*`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Template {
    /// Empty when it is saved for the first time: Core then gives it one.
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// The colour of its icon, one of the project colours; `grey` when empty.
    #[serde(default)]
    pub color: String,
    /// Absent: the default agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentKind>,
    /// Absent: this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub workspace: WorkspaceKind,
    /// The repository of a worktree, or the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    /// Name of the new branch, with blanks: "fix/{ticket}".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_pattern: Option<String>,
    /// The first message, with blanks in `{braces}`.
    #[serde(default)]
    pub first_prompt: String,
    /// Claude only. Absent: the setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_control: Option<bool>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    /// In progress, open.
    Info,
    /// Done, passed, approved.
    Good,
    /// Failed, blocked, changes requested.
    Bad,
    /// Waits for the owner.
    Attention,
    #[default]
    #[serde(other)]
    Neutral,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemChip {
    pub text: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemFact {
    pub label: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemSection {
    pub title: String,
    /// Shown after the title: "4", "2/5".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<String>,
    /// Starts closed.
    pub collapsed: bool,
    /// What the section holds: one of the three is filled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub markdown: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<ItemLink>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<ItemComment>,
    /// A last line in quiet text: "12 older comments are in Jira".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A row: a subtask, a linked issue, a check, an attachment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemLink {
    /// Before the title: "blocks", "DO-130".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chip: Option<ItemChip>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Of a file of a ticket: what `bundles.from_ticket` takes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemComment {
    pub author: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<DateTime<Utc>>,
    /// "src/upload.rs, line 40".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chip: Option<ItemChip>,
    pub markdown: String,
    /// The message the owner reacted to.
    pub marked: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DigestState {
    #[default]
    Working,
    Ready,
    /// `Digest::problem` says why; the conversation is there all the same.
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Digest {
    pub state: DigestState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub estimated_cost_usd: f64,
    /// Models whose tokens could not be priced (their cost counts as zero).
    /// Sorted and deduplicated; `<unknown>` means the log named no model.
    #[serde(default)]
    pub unpriced_models: Vec<String>,
}

/// Who opened an agent that was not opened in an app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenedBy {
    /// The name of the agent that opened it; absent for any other program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The computer that asked: "local" or a host's name.
    pub host: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub source_item_id: Option<String>,
    pub agent: AgentKind,
    pub host: String,
    pub workspace_kind: WorkspaceKind,
    pub path: String,
    #[serde(default)]
    pub repo_path: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub graduated_to: Option<String>,
    pub tmux_target: String,
    pub state: SessionState,
    #[serde(default)]
    pub waiting_reason: Option<WaitingReason>,
    /// The oldest open question of the agent. Core keeps it in memory; it is not stored.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "known_question"
    )]
    pub question: Option<Question>,
    /// The owner keeps it on top of the list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(default)]
    pub pr_url: Option<String>,
    /// Its pull request has failed checks, comments or a request for changes, or is ready to
    /// merge. Kept with the agent, so that an app can mark it without asking about every one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pull_needs_you: bool,
    /// Why the session is `failed`; absent otherwise.
    #[serde(default)]
    pub failure_reason: Option<String>,
    /// The agent CLI's own id of the conversation it is in, used to resume it after its run ended.
    /// Claude: at first the session id; Codex: captured from its first hook payload.
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// The conversations this session had before `conversation_id`, whose usage counts too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier_conversations: Vec<String>,
    /// The agent has produced a hook event: there is a conversation that must not be silently
    /// replaced by a fresh one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_started: bool,
    /// The agent seems to go in circles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circles: Option<crate::watch::Circles>,
    /// "It is fine": this agent is not watched for circles.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub circles_quiet: bool,
    /// The cards of files that another agent changes too, without the quiet ones.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub collisions: u32,
    /// The agent stopped for a limit of the plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_stop: Option<crate::watch::LimitStop>,
    /// Claude is started with its Remote Control on, also when it is resumed. Off for sessions
    /// stored before this field existed: the owner was never asked about those.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remote_control: bool,
    /// Names of other running agents that had this session's folder when it was created. Said once,
    /// to the owner; nothing is refused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_agents: Vec<String>,
    /// Who opened it, when it was not opened in an app. Kept for the life of the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_by: Option<OpenedBy>,
    /// Who runs the agent's CLI right now. Absent (`none`) for an old Core.
    #[serde(default, skip_serializing_if = "TerminalStatus::is_none")]
    pub terminal: TerminalStatus,
    /// How the last run ended without the agent being finished; cleared by the next start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interruption: Option<Interruption>,
    /// The last message of the agent's most recent turn (`Stop`'s `last_assistant_message`),
    /// kept after the agent has ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message: Option<String>,
    /// When the last hook event of the agent arrived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub ended_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub usage: TokenUsage,
    /// How far the agent is. Core keeps it apart from the stored session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<crate::progress::Progress>,
    /// When its copy of the code was freed, while it is not brought back. Core keeps it apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_removed_at: Option<DateTime<Utc>>,
    /// How many files the agent read and changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<crate::files_seen::SeenCounts>,
    /// Processes and containers of this agent that listen on a port.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub running: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<crate::account::Account>,
    /// The engines of the agent, in the order of first use. Left out while there is one engine.
    /// An engine this build does not know is left out alone.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::switch::known_engine_tabs"
    )]
    pub engines: Vec<crate::switch::EngineTab>,
    /// The switch of the engine that is under way. A phase this build does not know is no switch.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::switch::known_switching"
    )]
    pub switching: Option<crate::switch::Switching>,
    /// Switching at a limit for this agent. Left out while the agent follows Settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_limit: Option<crate::switch::OnLimit>,
    /// The routine that started it, and the run of that routine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine: Option<crate::routines::SessionRoutine>,
}

pub(crate) fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A question this build cannot read, such as one of a kind a newer Core has, is left out alone:
/// the session, and the list it is in, are still read.
fn known_question<'de, D: serde::Deserializer<'de>>(wire: D) -> Result<Option<Question>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(wire)?;
    Ok(value.and_then(|v| serde_json::from_value(v).ok()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionKind {
    Permission,
    Choice,
    Plan,
    /// The turn ended with a question.
    Message,
}

/// What an agent asks its owner. Every text is plain text of at most 16 KB.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    /// New for every question.
    pub id: String,
    pub kind: QuestionKind,
    /// The words of the bar.
    pub title: String,
    /// What is asked, shown whole.
    pub text: String,
    /// The command, the path or the like.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub yes_no: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<AskedQuestion>,
    /// The kind of subagent that asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// What the terminal shows once it takes the answer, when it does not at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialog: Option<String>,
    /// The first line of the command that this dialog must show, when it is about a command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialog_command: Option<String>,
    /// Not all of what is asked is shown: only parts are known, or it was too long. Core takes no
    /// Yes for it; that is given in the terminal.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub incomplete: bool,
    /// A permission whose `detail` is one short line, shown whole. Only then a client may offer
    /// Yes away from the full card.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub brief: bool,
    pub position: u32,
    pub count: u32,
    pub asked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedQuestion {
    pub question: String,
    pub header: String,
    pub multi: bool,
    pub options: Vec<QuestionOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}

impl TerminalStatus {
    pub fn is_none(&self) -> bool {
        *self == TerminalStatus::None
    }
}

/// How an agent's last run ended without the agent being finished.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interruption {
    pub cause: InterruptionCause,
    /// The last turn event was not `Stop`, `Interrupt` or `StopFailure`: a step may be half done.
    pub was_working: bool,
    pub at: DateTime<Utc>,
}

/// How long `yard run` waits while stopping its CLI (section 5 of the design).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopPlan {
    /// After SIGTERM to the CLI: wait this long before SIGKILL to it.
    pub term_wait_ms: u64,
    /// After SIGTERM to what the CLI left behind: wait this long before SIGKILL to the rest.
    pub kill_wait_ms: u64,
}

impl Default for StopPlan {
    fn default() -> Self {
        Self {
            term_wait_ms: 5000,
            kill_wait_ms: 2000,
        }
    }
}

/// What `yard run` needs to start one CLI. The environment holds secrets: it is sent only to the
/// process that claimed the run, goes into `execve` and nowhere else, and `Debug` shows names only.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Launch {
    pub run_id: String,
    /// Grows with every offer for the session; a run holds one generation.
    pub generation: u64,
    pub kind: LaunchKind,
    pub argv: Vec<String>,
    /// Exactly the environment of the CLI, apart from the terminal variables `yard run` adds.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub stop: StopPlan,
    /// A second program that `yard run` starts beside the CLI. A `yard` that does not know it
    /// would start the CLI alone, so Core sends it only to one that does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<LaunchHelper>,
}

/// The `kind` of the helper that is OpenCode's server.
pub const HELPER_OPENCODE_SERVER: &str = "opencode_server";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchHelper {
    pub kind: String,
    pub argv: Vec<String>,
    /// Switchyard's words for the agent, then the owner's message. Sent only when the
    /// conversation has no message yet. Not in `Debug`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_message: Option<String>,
    /// The message with which a conversation that exists goes on. Sent once for this launch.
    /// Not in `Debug`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_message: Option<String>,
}

impl std::fmt::Debug for LaunchHelper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchHelper")
            .field("kind", &self.kind)
            .field("program", &self.argv.first())
            .field("argc", &self.argv.len())
            .finish()
    }
}

impl std::fmt::Debug for Launch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The prompt is in argv and the secrets are in env: show the program, the count and the
        // variable names, never values.
        f.debug_struct("Launch")
            .field("run_id", &self.run_id)
            .field("generation", &self.generation)
            .field("kind", &self.kind)
            .field("program", &self.argv.first())
            .field("argc", &self.argv.len())
            .field("env_names", &self.env.keys().collect::<Vec<_>>())
            .field("cwd", &self.cwd)
            .field("stop", &self.stop)
            .field("helper", &self.helper)
            .finish()
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunExit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// The signal that ended the CLI, when it did not exit by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    pub cause: ExitCause,
    /// What became of the launch's message, as far as `yard run` saw it. Absent when it is not
    /// known or there was none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_message: Option<MessageFate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageFate {
    /// The agent's server has it.
    Taken,
    /// It is not in the conversation.
    NotSent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CredentialBinding {
    pub name: String,
    pub kind: CredentialKind,
    /// Role ARN, `op://` reference or keychain item name. Never a secret value.
    pub reference: String,
    pub ttl_seconds: u32,
    /// The environment variable that holds the value in every agent.
    #[serde(default)]
    pub env_var: Option<String>,
    /// SSO profile used as the source identity for `AwsRole` bindings.
    #[serde(default)]
    pub aws_source_profile: Option<String>,
    #[serde(default)]
    pub aws_region: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Host {
    pub name: String,
    pub ssh_target: String,
    #[serde(default)]
    pub daemon_version: Option<String>,
    pub status: HostStatus,
    /// Only when `status` is `needs_update`: the exact command that updates the Runner there. The
    /// owner runs it on the computer Core runs on; clients only show it, as text to copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_command: Option<String>,
    /// The `claude` and `codex` the owner chose there; empty: found automatically. A Core that
    /// knows them always sends them; `None` comes from an older one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_path: Option<String>,
    /// The `opencode` the owner chose there; absent: found automatically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opencode_path: Option<String>,
}

impl Host {
    /// `yard host add <name> <target>`, quoted for a shell where a word needs it.
    pub fn update_command_for(name: &str, ssh_target: &str) -> String {
        fn word(text: &str) -> String {
            let plain = |c: char| c.is_ascii_alphanumeric() || "@._:/+%=-".contains(c);
            if !text.is_empty() && text.chars().all(plain) {
                text.to_string()
            } else {
                format!("'{}'", text.replace('\'', "'\\''"))
            }
        }
        format!("yard host add {} {}", word(name), word(ssh_target))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoConfig {
    pub path: String,
    pub default_base_branch: String,
    pub default_agent: AgentKind,
    pub worktree_root: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub session_id: String,
    pub kind: NoteKind,
    pub body: String,
    pub exported: bool,
    pub created_at: DateTime<Utc>,
}

/// A skill or plugin installed for one of the agent CLIs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Extension {
    /// Stable identifier, unique across CLIs, kinds and scopes. Opaque to clients.
    pub id: String,
    pub kind: ExtensionKind,
    pub agent: AgentKind,
    pub scope: ExtensionScope,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub version: Option<String>,
    /// Marketplace or repository it was installed from.
    #[serde(default)]
    pub source: Option<String>,
    pub path: String,
    pub enabled: bool,
    /// False when the CLI offers no way to switch it on or off.
    pub can_toggle: bool,
    pub can_remove: bool,
    /// Id of the plugin that provides this skill.
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Parts that run code: `hooks`, `mcp_servers`, ...
    #[serde(default)]
    pub runs_code: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtensionDetail {
    pub extension: Extension,
    /// SKILL.md or the plugin's README.
    pub markdown: String,
    /// File paths relative to `extension.path`.
    pub files: Vec<String>,
    /// Skills provided by a plugin.
    #[serde(default)]
    pub skills: Vec<Extension>,
}

/// A plugin offered by a configured marketplace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AvailablePlugin {
    pub agent: AgentKind,
    pub name: String,
    pub marketplace: String,
    pub description: String,
    #[serde(default)]
    pub version: Option<String>,
    pub installed: bool,
    /// Parts that run code. `None` means it can't be told before install;
    /// an empty list means the plugin's files were checked locally and nothing runs code;
    /// otherwise the parts found or declared.
    #[serde(default)]
    pub runs_code: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marketplace {
    pub agent: AgentKind,
    pub name: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleFile {
    pub scope: RuleScope,
    pub path: String,
    /// CLI that reads this file: CLAUDE.md for Claude, AGENTS.md for Codex.
    pub agent: AgentKind,
    pub content: String,
}

/// A session `sessions.remove` left on the list, and why, in plain words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptSession {
    pub id: String,
    pub reason: String,
}

/// The answer of `sessions.remove`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveSessionsResult {
    pub removed: Vec<String>,
    pub kept: Vec<KeptSession>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FinishSteps {
    pub open_draft_pr: bool,
    pub comment_back: bool,
    pub remove_worktree: bool,
    pub export_to_obsidian: bool,
}

impl Default for FinishSteps {
    fn default() -> Self {
        Self {
            open_draft_pr: true,
            comment_back: true,
            remove_worktree: true,
            export_to_obsidian: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub poll_interval_seconds: u64,
    pub jira_base_url: String,
    pub jira_email: String,
    pub jira_jql: String,
    pub slack_trigger_emoji: String,
    /// `https://yumdrake.example.com`: the server of both Yumdrake logins. Empty: none.
    pub yumdrake_url: String,
    /// The Jira boards shown on the page "Jira boards". Empty: no page.
    pub jira_boards: Vec<crate::boards::JiraBoardChoice>,
    /// Whether the Inbox has the failed runs of everybody, not only the owner's.
    pub yumdrake_everyone: bool,
    /// Since when it has. Core's own: what a client sends is not kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yumdrake_everyone_since: Option<DateTime<Utc>>,
    pub enabled_sources: Vec<SourceKind>,
    pub default_agent: AgentKind,
    pub scratch_root: String,
    pub graduate_root: String,
    pub finish_defaults: FinishSteps,
    pub obsidian_export_dir: String,
    /// Look for new releases in the background. "Check now" works either way.
    pub check_for_updates: bool,
    /// Switching at a limit, for every agent that has no setting of its own.
    pub on_limit: crate::switch::OnLimit,
    /// Full path of `claude` on this computer (`~/` allowed). Empty: found automatically.
    pub claude_path: String,
    /// Full path of `codex` on this computer (`~/` allowed). Empty: found automatically.
    pub codex_path: String,
    /// Full path of `opencode` on this computer (`~/` allowed). Empty: found automatically.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub opencode_path: String,
    /// Ask a headless Claude Code or Codex which repository a new agent needs (see
    /// `workspace.suggest`). Off: only a link in the text can name it, and nothing is sent.
    pub suggest_workspace: bool,
    /// New Claude Code agents can be followed and steered from claude.ai and the Claude app. While
    /// it is on, Anthropic also stores the conversation.
    pub remote_control: bool,
    /// A notice when an agent seems to go in circles. Off: the bar is shown all the same.
    pub notice_circles: bool,
    /// Notices about the limits of the plans.
    pub limit_notices: bool,
    /// Type "Continue where you stopped." into the agents that a limit stopped, after its reset.
    pub continue_after_limit: bool,
    /// The New agent form starts with the tool that has more of its limit left.
    pub suggest_agent_by_limits: bool,
    /// Agents that Switchyard starts or continues keep a list of their steps, unless the owner's
    /// own setting of the tool says otherwise.
    pub step_lists: bool,
    /// "Let agents state their plan": an agent that Switchyard starts or continues is told the
    /// command `yard plan`.
    pub plan_reports: bool,
    /// "Tell agents how to open other agents": an agent is told the command `yard new`.
    pub teach_open_agents: bool,
    /// An opened ticket is checked for what an agent would miss (`inbox.ready`). Off: nothing is
    /// sent anywhere.
    pub ticket_check: bool,
    /// Look by itself, once a week, for what agents should know (`teach.*`).
    pub teach_suggestions: bool,
    /// More tools for `sessions.toolbox`: names only.
    pub toolbox_names: Vec<String>,
    /// Ask AWS once, at each start of an agent that has AWS, which account it is.
    pub ask_aws_identity: bool,
    pub account_marks: Vec<crate::account::AccountMark>,
    pub aws: AwsSettings,
    /// Calendar and held notifications.
    pub calendar: crate::calendar::CalendarSettings,
    pub telemetry: crate::telemetry::TelemetrySettings,
    pub launcher: crate::launcher::LauncherSettings,
}

/// `Settings.aws`. `settings.save` replaces the whole of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AwsSettings {
    /// Where alarms are looked for. Empty: the regions of the profiles that are on.
    pub regions: Vec<String>,
    /// Alarms in the Inbox.
    pub alarms: bool,
    /// Only an alarm with this tag is shown. Empty: none is.
    pub tag_key: String,
    /// Empty: any value.
    pub tag_value: String,
    /// Unusual costs in the Inbox.
    pub costs: bool,
    /// The profiles asked about costs. Empty: all that are on.
    pub cost_profiles: Vec<String>,
    /// The impact in US dollars from which a cost is shown; 0 or more.
    pub cost_min_usd: f64,
    /// Only what the owner changed: a profile that is not named here is on, unless an earlier
    /// one has its account.
    pub profiles: Vec<AwsProfileChoice>,
}

impl Default for AwsSettings {
    fn default() -> Self {
        Self {
            regions: Vec::new(),
            alarms: true,
            tag_key: String::new(),
            tag_value: String::new(),
            costs: true,
            cost_profiles: Vec::new(),
            cost_min_usd: 5.0,
            profiles: Vec::new(),
        }
    }
}

/// Whether the owner has one SSO profile on or off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwsProfileChoice {
    pub name: String,
    pub on: bool,
}

/// One SSO profile of the owner's AWS configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwsProfile {
    pub name: String,
    pub account_id: String,
    /// The region the profile names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    pub on: bool,
    /// Only on a profile that is off: the one that is on for the same account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as: Option<String>,
    /// The sentence to show for what is wrong.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Only for an expired login: what the owner can run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

/// The answer of `aws.profiles`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AwsProfiles {
    pub profiles: Vec<AwsProfile>,
    /// The regions in use, also when the setting is empty.
    pub regions: Vec<String>,
    /// How often alarms are checked.
    pub round_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cost_check: Option<DateTime<Utc>>,
    /// What the cost checks cost, for the profiles that are asked.
    pub cost_per_month_usd: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            poll_interval_seconds: 120,
            jira_base_url: String::new(),
            jira_email: String::new(),
            jira_jql: "assignee = currentUser() AND statusCategory != Done".into(),
            slack_trigger_emoji: "robot_face".into(),
            yumdrake_url: String::new(),
            jira_boards: Vec::new(),
            yumdrake_everyone: false,
            yumdrake_everyone_since: None,
            enabled_sources: Vec::new(),
            default_agent: AgentKind::Claude,
            scratch_root: "~/switchyard/scratch".into(),
            graduate_root: "~/IdeaProjects".into(),
            finish_defaults: FinishSteps::default(),
            obsidian_export_dir: String::new(),
            check_for_updates: true,
            on_limit: crate::switch::OnLimit::default(),
            claude_path: String::new(),
            codex_path: String::new(),
            opencode_path: String::new(),
            suggest_workspace: true,
            remote_control: true,
            notice_circles: true,
            limit_notices: true,
            continue_after_limit: false,
            suggest_agent_by_limits: false,
            step_lists: true,
            plan_reports: true,
            teach_open_agents: true,
            ticket_check: true,
            teach_suggestions: true,
            toolbox_names: Vec::new(),
            ask_aws_identity: true,
            account_marks: Vec::new(),
            aws: AwsSettings::default(),
            calendar: Default::default(),
            telemetry: Default::default(),
            launcher: Default::default(),
        }
    }
}

/// Where the program of an agent CLI on this computer comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramSource {
    /// The owner set its path.
    Setting,
    /// Found through the owner's shell.
    Found,
    Missing,
}

/// One entry of `agents.programs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentProgram {
    pub agent: AgentKind,
    pub source: ProgramSource,
    /// Full path; null when missing.
    pub path: Option<String>,
    /// Why it cannot be started, in the owner's words.
    #[serde(default)]
    pub problem: Option<String>,
}

/// What the updater is doing right now. Whether there is something to install is
/// `UpdateStatus::available`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePhase {
    #[default]
    Idle,
    Checking,
    Downloading,
    /// The system asks for the owner's password, then replaces the installed files.
    Installing,
}

/// A release that is newer than the installed version and has a package for this system.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AvailableUpdate {
    pub version: String,
    /// Release notes as Markdown, from the release page: untrusted text.
    #[serde(default)]
    pub notes: String,
    /// The release page.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub published_at: Option<DateTime<Utc>>,
    /// Download size in bytes.
    #[serde(default)]
    pub size: u64,
}

/// Result of the `updates.*` methods and data of the `update_changed` event.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateStatus {
    /// Version of the running Core.
    pub current_version: String,
    #[serde(default)]
    pub phase: UpdatePhase,
    #[serde(default)]
    pub available: Option<AvailableUpdate>,
    /// Percent, while downloading.
    #[serde(default)]
    pub progress: Option<u8>,
    /// Why the last check or install did not work, in the owner's words.
    #[serde(default)]
    pub error: Option<String>,
    /// Why this copy cannot update itself (for example a developer build). Null when it can.
    #[serde(default)]
    pub blocker: Option<String>,
    #[serde(default)]
    pub last_checked: Option<DateTime<Utc>>,
}

wire_enum!(
    /// Whether a connection really works.
    #[derive(Default)]
    ConnectorState {
        NotSet,
        Connected,
        Refused,
        Incomplete,
        Unreachable,
        #[default]
        Unchecked,
    }
);

wire_enum!(ConnectorAccess { ReadOnly, Changes });

/// One connector: what is stored and what the service last said. The token is never returned.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ConnectorStatus {
    /// `jira`, `github`, `slack`, `onepassword`, `yumdrake` (the Inbox), `yumdrake_agents` or
    /// `aws`.
    pub name: String,
    pub is_set: bool,
    /// An older Core sends none.
    #[serde(default)]
    pub state: ConnectorState,
    /// Who the token belongs to, and where.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// The sentence to show for what is wrong.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// With `incomplete`: the permissions the token lacks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worked_at: Option<DateTime<Utc>>,
    /// What the token may do. Only the two Yumdrake entries say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<ConnectorAccess>,
    /// A sentence to show that is no problem.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// `yumdrake_agents`: whether the command `yumdrake` is missing on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_missing: Option<bool>,
    /// What the owner can run about `problem`. Only `aws` says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

/// Result of `usage.summary`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageSummary {
    pub total: TokenUsage,
    pub by_session: BTreeMap<String, TokenUsage>,
    /// Union of the unpriced models of all sessions in the summary.
    #[serde(default)]
    pub unpriced_models: Vec<String>,
}

#[cfg(test)]
mod direct_terminal_tests {
    use super::*;
    use serde_json::json;

    fn launch() -> Launch {
        Launch {
            run_id: "run-1".into(),
            generation: 3,
            kind: LaunchKind::Local,
            argv: vec!["/usr/bin/claude".into(), "--resume".into(), "abc".into()],
            env: BTreeMap::from([
                ("ANTHROPIC_API_KEY".into(), "sk-very-secret-value".into()),
                ("SWITCHYARD_SESSION_ID".into(), "s1".into()),
            ]),
            cwd: "/work/tree".into(),
            stop: StopPlan {
                term_wait_ms: 5000,
                kill_wait_ms: 2000,
            },
            helper: None,
        }
    }

    #[test]
    fn launch_round_trips_and_debug_hides_env() {
        let original = launch();
        let wire = serde_json::to_value(&original).unwrap();
        assert_eq!(wire["kind"], "local");
        assert_eq!(wire["env"]["ANTHROPIC_API_KEY"], "sk-very-secret-value");
        assert_eq!(
            serde_json::from_value::<Launch>(wire).unwrap(),
            original,
            "round trip"
        );
        let shown = format!("{:?} {:#?}", original, original);
        assert!(!shown.contains("sk-very-secret-value"), "{shown}");
        assert!(shown.contains("ANTHROPIC_API_KEY"), "names stay visible");
        assert!(shown.contains("SWITCHYARD_SESSION_ID"));
    }

    #[test]
    fn an_ssh_launch_needs_only_the_argv() {
        let parsed: Launch = serde_json::from_value(json!({
            "run_id": "r", "generation": 1, "kind": "ssh", "argv": ["ssh", "-tt", "--", "h"]
        }))
        .unwrap();
        assert_eq!(parsed.kind, LaunchKind::Ssh);
        assert!(parsed.env.is_empty());
        assert_eq!(parsed.stop, StopPlan::default());
        assert_eq!(parsed.stop.term_wait_ms, 5000);
        assert_eq!(parsed.stop.kill_wait_ms, 2000);
    }

    #[test]
    fn old_session_json_without_new_fields_parses() {
        let old = json!({
            "id": "s1", "name": "n", "agent": "claude", "host": "local",
            "workspace_kind": "scratch", "path": "/p", "tmux_target": "t",
            "state": "running", "created_at": "2026-03-04T10:00:00Z"
        });
        let s: Session = serde_json::from_value(old).unwrap();
        assert_eq!(s.terminal, TerminalStatus::None);
        assert!(s.interruption.is_none());
        assert!(s.last_message.is_none());
        assert!(s.last_event_at.is_none());
        // and nothing new is written while it is empty
        let back = serde_json::to_value(&s).unwrap();
        for key in ["terminal", "interruption", "last_message", "last_event_at"] {
            assert!(back.get(key).is_none(), "{key} should be omitted");
        }
    }

    #[test]
    fn new_session_fields_use_snake_case_names() {
        let mut s: Session = serde_json::from_value(json!({
            "id": "s1", "name": "n", "agent": "codex", "host": "local",
            "workspace_kind": "scratch", "path": "/p", "tmux_target": "",
            "state": "waiting_on_me", "waiting_reason": "interrupted",
            "created_at": "2026-03-04T10:00:00Z",
            "terminal": "elsewhere",
            "interruption": {"cause": "core_lost", "was_working": true, "at": "2026-03-04T10:05:00Z"},
            "last_message": "done", "last_event_at": "2026-03-04T10:04:00Z"
        }))
        .unwrap();
        assert_eq!(s.waiting_reason, Some(WaitingReason::Interrupted));
        assert_eq!(s.terminal, TerminalStatus::Elsewhere);
        assert_eq!(
            s.interruption.as_ref().unwrap().cause,
            InterruptionCause::CoreLost
        );
        assert!(s.interruption.as_ref().unwrap().was_working);
        s.waiting_reason = Some(WaitingReason::Terminal);
        assert_eq!(
            serde_json::to_value(&s).unwrap()["waiting_reason"],
            "terminal"
        );
    }

    #[test]
    fn exit_and_cause_names_are_stable() {
        let causes: Vec<String> = ExitCause::ALL
            .iter()
            .map(|c| serde_json::to_value(c).unwrap().as_str().unwrap().into())
            .collect();
        assert_eq!(
            causes,
            [
                "exited",
                "terminal_closed",
                "stopped",
                "restart",
                "connection"
            ]
        );
        let causes: Vec<String> = InterruptionCause::ALL
            .iter()
            .map(|c| serde_json::to_value(c).unwrap().as_str().unwrap().into())
            .collect();
        assert_eq!(
            causes,
            [
                "app_quit",
                "terminal_closed",
                "connection",
                "core_lost",
                "update",
                "unknown"
            ]
        );
        let exit: RunExit =
            serde_json::from_value(json!({"signal": 15, "cause": "stopped"})).unwrap();
        assert_eq!(exit.exit_code, None);
        assert_eq!(exit.signal, Some(15));
        // An older `yard` or Runner says nothing of the message, and nothing is written for it.
        assert_eq!(exit.next_message, None);
        let wire = serde_json::to_value(&exit).unwrap();
        assert!(wire.get("next_message").is_none(), "{wire}");
        for (fate, name) in [
            (MessageFate::Taken, "taken"),
            (MessageFate::NotSent, "not_sent"),
        ] {
            assert_eq!(serde_json::to_value(fate).unwrap(), name);
        }
    }
}

/// A git repository on this computer that a new agent could work in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoCandidate {
    pub path: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestConfidence {
    High,
    Medium,
    Low,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestMethod {
    /// The text names a pull request, issue or repository URL of exactly one candidate.
    Link,
    /// A headless Claude Code or Codex chose among the candidates.
    Agent,
    None,
}

/// Answer of `workspace.suggest`. Never an error for a failed suggestion: `method: none` and a
/// `problem` in words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceSuggestion {
    pub primary: Option<RepoCandidate>,
    #[serde(default)]
    pub also: Vec<RepoCandidate>,
    pub confidence: SuggestConfidence,
    /// One plain line, 200 characters at most. Untrusted: show it as text.
    pub reason: String,
    pub method: SuggestMethod,
    #[serde(default)]
    pub problem: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_without_brief_reads_as_false_and_false_is_left_out() {
        let sent = r#"{"id":"q1","kind":"permission","title":"Wants to run a command",
            "text":"Wants to run a command","detail":"cargo test","yes_no":true,
            "position":1,"count":1,"asked_at":"2026-12-26T10:00:00Z"}"#;
        let mut question: Question = serde_json::from_str(sent).unwrap();
        assert!(!question.brief);
        assert!(serde_json::to_value(&question)
            .unwrap()
            .get("brief")
            .is_none());
        question.brief = true;
        assert_eq!(serde_json::to_value(&question).unwrap()["brief"], true);
    }

    #[test]
    fn a_session_without_opened_by_reads_and_leaves_it_out() {
        let sent = r#"{"id":"s1","name":"api-fix","agent":"codex","host":"local",
            "workspace_kind":"scratch","path":"/w","tmux_target":"","state":"running",
            "created_at":"2026-12-26T10:00:00Z","updated_at":"2026-12-26T10:00:00Z"}"#;
        let mut session: Session = serde_json::from_str(sent).unwrap();
        assert_eq!(session.opened_by, None);
        let written = serde_json::to_value(&session).unwrap();
        assert!(written.get("opened_by").is_none());

        session.opened_by = Some(OpenedBy {
            agent: Some("planner".into()),
            host: "local".into(),
        });
        let written = serde_json::to_value(&session).unwrap();
        assert_eq!(
            written["opened_by"],
            serde_json::json!({"agent": "planner", "host": "local"})
        );
        let read: Session = serde_json::from_value(written).unwrap();
        assert_eq!(read, session);
        session.opened_by = Some(OpenedBy {
            agent: None,
            host: "local".into(),
        });
        assert_eq!(
            serde_json::to_value(&session).unwrap()["opened_by"],
            serde_json::json!({"host": "local"})
        );
    }
}
