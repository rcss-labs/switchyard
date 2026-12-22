//! Entities from section 5 of the design document.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Declares a snake_case string enum that is comparable, hashable and serializable.
macro_rules! wire_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }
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
    WaitingReason { PlanReady, Approval, Question, CredentialsUnavailable }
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
    Env
});
wire_enum!(CredentialVisibility {
    HelperOnly,
    EnvVisible
});
wire_enum!(HostStatus {
    Connected,
    Connecting,
    Disconnected
});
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
    /// The agent CLI's own conversation id, used to resume it after tmux is lost. Claude: the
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
    /// written out.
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
    /// The tool that asked cannot be allowed one file: the answers are to open the folder
    /// (`session` with `open_folder`) or to deny.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_whole_folder: bool,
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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            poll_interval_seconds: 120,
            jira_base_url: String::new(),
            jira_email: String::new(),
            jira_jql: "assignee = currentUser() AND statusCategory != Done".into(),
            slack_trigger_emoji: "robot_face".into(),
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
