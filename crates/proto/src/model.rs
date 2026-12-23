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
    Slack
});
wire_enum!(AgentKind { Claude, Codex });
wire_enum!(WorkspaceKind {
    Worktree,
    Folder,
    Scratch
});
wire_enum!(SessionState {
    Preparing,
    Planning,
    WaitingOnMe,
    Running,
    Review,
    Done,
    Failed
});
wire_enum!(
    /// Why a session is in `WaitingOnMe`.
    ///
    /// `Terminal`: the CLI is asking something Core cannot see (its trust dialog, a login, an
    /// update notice, the sandbox's network prompt); the owner answers it in the terminal.
    /// `Interrupted`: the agent was stopped in the middle of a turn and waits for Continue.
    WaitingReason { PlanReady, Approval, Question, CredentialsUnavailable, Terminal, Interrupted }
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

wire_enum!(
    /// The answer of `hook.permission`.
    PermissionAnswer {
        Allow,
        Deny,
        /// Nobody decided in time (or there is nothing to decide): leave it to the CLI's own dialog.
        Undecided
    }
);

wire_enum!(RuleMode { Allow, Ask, Block });
wire_enum!(
    /// One variant per row of the capability table in design section 8.1.
    Capability {
        WorkspaceFiles,
        LocalCommands,
        FilesOutsideWorkspace,
        GitPushOwnBranch,
        OpenDraftPr,
        MarkPrReady,
        PushProtectedOrMerge,
        AwsRead,
        AwsWriteNonprod,
        AwsWriteProd,
        TerraformPlan,
        TerraformApply,
        UseCredentialHelpers,
        ReadRawSecrets,
        WriteBackComments,
        NetworkOutsideAllowlist,
        InstallSystemPackages,
        // Not a row of the design table: attempts to disable or bypass the guardrails
        // (control surface, hook settings, terminal multiplexers, services, nested agents
        // without their sandbox). Block and never approvable.
        TamperWithGuardrails,
    }
);
impl Capability {
    /// The readable name the apps show (and the agent sees in a hook's reason).
    pub fn label(self) -> &'static str {
        match self {
            Capability::WorkspaceFiles => "Workspace files",
            Capability::LocalCommands => "Local commands",
            Capability::FilesOutsideWorkspace => "Files outside workspace",
            Capability::GitPushOwnBranch => "Git push, own branch",
            Capability::OpenDraftPr => "Open draft PR",
            Capability::MarkPrReady => "Mark PR ready",
            Capability::PushProtectedOrMerge => "Push protected branch / merge",
            Capability::AwsRead => "AWS read",
            Capability::AwsWriteNonprod => "AWS write, non-prod",
            Capability::AwsWriteProd => "AWS write, prod",
            Capability::TerraformPlan => "Terraform plan",
            Capability::TerraformApply => "Terraform apply",
            Capability::UseCredentialHelpers => "Use credential helpers",
            Capability::ReadRawSecrets => "Read raw secrets",
            Capability::WriteBackComments => "Write back comments",
            Capability::NetworkOutsideAllowlist => "Network outside allowlist",
            Capability::InstallSystemPackages => "Install system packages",
            Capability::TamperWithGuardrails => "Tamper with guardrails",
        }
    }
}

wire_enum!(ApprovalDecision {
    Once,
    Session,
    Always,
    Deny
});
wire_enum!(AnsweredFrom { App, Terminal });
wire_enum!(CredentialKind {
    AwsRole,
    OnePassword,
    Keychain,
    Kwallet,
    SecretService,
    Env,
    AwsSecretsManager
});
wire_enum!(CredentialVisibility {
    HelperOnly,
    EnvVisible
});
wire_enum!(
    /// `NeedsUpdate`: the Runner there is too old for this Core; nothing is sent to it.
    HostStatus { Connected, Connecting, Disconnected, NeedsUpdate }
);
wire_enum!(ExtensionKind { Plugin, Skill });
wire_enum!(
    /// Where an extension comes from. `Plugin` means it is part of a plugin.
    ExtensionScope { User, Project, Local, Plugin, Builtin }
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

/// Name of the implicit local host.
pub const LOCAL_HOST: &str = "local";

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
    pub policy: String,
    #[serde(default)]
    pub overrides: BTreeMap<Capability, RuleMode>,
    pub state: SessionState,
    #[serde(default)]
    pub waiting_reason: Option<WaitingReason>,
    #[serde(default)]
    pub pr_url: Option<String>,
    /// Why the session is `failed`; absent otherwise.
    #[serde(default)]
    pub failure_reason: Option<String>,
    /// The agent CLI's own conversation id, used to resume it after its run ended. Claude: the
    /// session id; Codex: captured from its first hook payload.
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// What the sandbox of this agent on this platform does not cover, in the owner's words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known_gaps: Vec<String>,
    /// The agent has produced a hook event: there is a conversation that must not be silently
    /// replaced by a fresh one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_started: bool,
    /// The session was started plan-first: nothing may be written until the owner approves the plan.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plan_first: bool,
    /// Claude is started with its Remote Control on, also when it is resumed. Off for sessions
    /// stored before this field existed: the owner was never asked about those.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remote_control: bool,
    /// Set only by `sessions.approve_plan`. A plan-first session without it is under the gate in
    /// every state (approval, question, failed, retried, resumed, rebooted); sessions stored before
    /// this field existed count as not approved.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plan_approved: bool,
    /// The session failed because the repository has its own Claude hooks and the owner has not
    /// accepted them (or they changed since). `outside_policy` lists them; retry with
    /// `trust_project_hooks` or `isolate_project`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_project_consent: bool,
    /// The exact hook definitions the owner accepted; consent ends when they change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consented_hooks: Option<String>,
    /// Things in the repository that run outside the policy: its Claude hooks and MCP servers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside_policy: Vec<String>,
    /// Project files that cannot be shown to the owner (symlink, too large, not parseable, too many
    /// rules), with the reason. While this is not empty `needs_project_consent` is true but trust
    /// is never offered: only running without the project's settings (`isolate_project`) or
    /// discarding the session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreviewable_files: Vec<String>,
    /// The repository uses Git LFS: files come as pointer files, because no filter runs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uses_lfs: bool,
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
    /// Folders the owner opened for this session, as resolved paths: writes there count as
    /// inside the workspace. Kept across resume and reboot, gone with the session. Local
    /// sessions only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_folders: Vec<String>,
    /// For each opened folder, the git directory outside it that belonged to it when it was opened
    /// (a linked worktree's or a submodule's; empty text: none). A different answer at a later
    /// launch opens nothing outside the folder.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub extra_folder_git: std::collections::BTreeMap<String, String>,
    /// Names of other running agents that had this session's folder or an opened folder when the
    /// session was created. Said once, to the owner; nothing is refused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_agents: Vec<String>,
    /// The opened folders the running agent was started with: its sandbox holds exactly these.
    /// A folder in `extra_folders` that is not here yet needs a restart of the agent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders_in_agent: Vec<String>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub ended_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub usage: TokenUsage,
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapabilityRule {
    pub mode: RuleMode,
    /// When false, neither an approval nor an override may loosen this rule.
    pub approvable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolicyProfile {
    pub name: String,
    pub rules: BTreeMap<Capability, CapabilityRule>,
    #[serde(default)]
    pub network_allowlist: Vec<String>,
    #[serde(default)]
    pub protected_branches: Vec<String>,
    /// AWS profile names treated as production.
    #[serde(default)]
    pub prod_aws_profiles: Vec<String>,
    /// Names of the credential bindings granted by this profile.
    #[serde(default)]
    pub credential_bindings: Vec<String>,
    /// MCP tools the owner has cleared: exact names (`mcp__server__tool`) or a server prefix
    /// ending in `*` (`mcp__server__*`). Every other MCP tool asks.
    #[serde(default)]
    pub mcp_allowlist: Vec<String>,
    /// AWS regions the sandbox may reach (`eu-west-1`). With credential bindings but no region,
    /// only the global AWS endpoints (STS, IAM) are opened.
    #[serde(default)]
    pub aws_regions: Vec<String>,
}

/// One gated part of a compound command: what it needs and the exact detail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatedPart {
    pub capability: Capability,
    pub detail: String,
    /// The host this part would open (network parts), as data from the policy decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    pub id: String,
    pub session_id: String,
    pub capability: Capability,
    pub detail: String,
    pub requested_at: DateTime<Utc>,
    #[serde(default)]
    pub decision: Option<ApprovalDecision>,
    #[serde(default)]
    pub answered_from: Option<AnsweredFrom>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub decided_at: Option<DateTime<Utc>>,
    /// Other gated parts of the same compound command, so the card can list all of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<GatedPart>,
    /// The host approving this would open in the agent's sandbox, from the policy decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// What approving really opens, in words for the owner (network approvals).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// The folder `approvals.decide` could open for the rest of the session (`open_folder`), set
    /// by Core from the policy decision when the only thing asked is writing outside the
    /// workspace of a local session, and never for a place that may not be opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<ApprovalFolder>,
}

/// The folder an approval could open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalFolder {
    /// The real path, links followed: exactly what is opened.
    pub path: String,
    /// The last part of the path, for display: hidden and direction-changing characters are
    /// written out. "home folder" for the owner's home, "whole computer" for `/`.
    pub name: String,
    /// `path` for display, written out like `name`.
    #[serde(default)]
    pub shown_path: String,
    /// What opening it means, in plain words for the owner.
    #[serde(default)]
    pub access: String,
    /// What a special folder is (logins, start files, programs, the home folder), in one
    /// sentence. Information, not a limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    pub is_repo: bool,
    /// The repository has uncommitted changes.
    pub dirty: bool,
    /// Names of other running agents that work in this folder or have it open. Only said, never
    /// a reason to refuse.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_agents: Vec<String>,
    /// One file cannot be allowed, because something else than the hook would still refuse the
    /// write: the answers are to open the folder (`session` with `open_folder`) or to deny.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_whole_folder: bool,
    /// The agent shows no dialog and no hook waits: the question stays open when the turn ends.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_dialog: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CredentialBinding {
    pub name: String,
    pub kind: CredentialKind,
    /// Role ARN, `op://` reference or keychain item name. Never a secret value.
    pub reference: String,
    pub ttl_seconds: u32,
    pub visibility: CredentialVisibility,
    /// Environment variable name for `EnvVisible` bindings.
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
    pub default_policy: String,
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
    /// Parts that run code outside the agent's sandbox: `hooks`, `mcp_servers`, ...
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
    /// Parts that run code outside the sandbox. `None` means it can't be told before install;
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
    /// Mentions from the last this many days, 0 to 365; 0 is no limit.
    pub slack_mention_days: u32,
    /// Which kinds of Slack items are fetched and listed.
    pub slack_mentions: bool,
    pub slack_saved: bool,
    pub slack_reactions: bool,
    pub enabled_sources: Vec<SourceKind>,
    pub default_agent: AgentKind,
    pub default_policy: String,
    pub plan_first_sourced: bool,
    pub plan_first_blank: bool,
    pub scratch_root: String,
    pub graduate_root: String,
    pub finish_defaults: FinishSteps,
    pub obsidian_export_dir: String,
    /// Run agents inside their CLI's OS sandbox, which allows only the per-session socket.
    pub sandbox_agents: bool,
    /// Look for new releases in the background. "Check now" works either way.
    pub check_for_updates: bool,
    /// Full path of `claude` on this computer (`~/` allowed). Empty: found automatically.
    pub claude_path: String,
    /// Full path of `codex` on this computer (`~/` allowed). Empty: found automatically.
    pub codex_path: String,
    /// Ask a headless Claude Code or Codex which repository a new agent needs (see
    /// `workspace.suggest`). Off: only a link in the text can name it, and nothing is sent.
    pub suggest_workspace: bool,
    /// New Claude Code agents can be followed and steered from claude.ai and the Claude app. While
    /// it is on, Anthropic also stores the conversation.
    pub remote_control: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            poll_interval_seconds: 120,
            jira_base_url: String::new(),
            jira_email: String::new(),
            jira_jql: "assignee = currentUser() AND statusCategory != Done".into(),
            slack_trigger_emoji: "robot_face".into(),
            slack_mention_days: 7,
            slack_mentions: true,
            slack_saved: true,
            slack_reactions: true,
            enabled_sources: Vec::new(),
            default_agent: AgentKind::Claude,
            default_policy: "balanced".into(),
            plan_first_sourced: true,
            plan_first_blank: false,
            scratch_root: "~/switchyard/scratch".into(),
            graduate_root: "~/IdeaProjects".into(),
            finish_defaults: FinishSteps::default(),
            obsidian_export_dir: String::new(),
            sandbox_agents: true,
            check_for_updates: true,
            claude_path: String::new(),
            codex_path: String::new(),
            suggest_workspace: true,
            remote_control: true,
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

/// One connector credential slot. The value is never returned.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorStatus {
    /// `jira`, `github`, `slack` or `onepassword`.
    pub name: String,
    pub is_set: bool,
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
            "workspace_kind": "scratch", "path": "/p", "tmux_target": "t", "policy": "balanced",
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
            "policy": "balanced", "state": "waiting_on_me", "waiting_reason": "interrupted",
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
