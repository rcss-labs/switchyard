// Hand-mirrored wire types of crates/proto (model.rs and rpc.rs). Field names and enum values are
// snake_case on the wire. Optional strings are empty QStrings when null or absent.
#pragma once

#include <QDate>
#include <QDateTime>
#include <QJsonArray>
#include <QJsonObject>
#include <QList>
#include <QMap>
#include <QString>
#include <QStringList>
#include <optional>

namespace sy {

// ---- enums: contiguous from 0, in the same order as the Rust variants --------------------------

template<class E> struct WireNames;
#define SY_WIRE_ENUM(Name, ...)                                              \
    template<> struct WireNames<Name> {                                      \
        static const QStringList &names() {                                  \
            static const QStringList n{__VA_ARGS__};                         \
            return n;                                                        \
        }                                                                    \
    };

enum class SourceKind { Jira, Github, Slack };
enum class AgentKind { Claude, Codex };
enum class SuggestConfidence { High, Medium, Low, None };
enum class WorkspaceKind { Worktree, Folder, Scratch };
enum class SessionState { Preparing, Planning, WaitingOnMe, Running, Review, Done, Failed };
enum class WaitingReason { PlanReady, Approval, Question, CredentialsUnavailable, Terminal, Interrupted };
enum class TerminalStatus { None, Wanted, Live, Elsewhere };
enum class RuleMode { Allow, Ask, Block };
enum class Capability {
    WorkspaceFiles, LocalCommands, FilesOutsideWorkspace, GitPushOwnBranch, OpenDraftPr, MarkPrReady,
    PushProtectedOrMerge, AwsRead, AwsWriteNonprod, AwsWriteProd, TerraformPlan, TerraformApply,
    UseCredentialHelpers, ReadRawSecrets, WriteBackComments, NetworkOutsideAllowlist, InstallSystemPackages,
    TamperWithGuardrails
};
enum class ApprovalDecision { Once, Session, Always, Deny };
enum class AnsweredFrom { App, Terminal };
enum class CredentialKind { AwsRole, OnePassword, Keychain, Kwallet, Env, SecretService };
enum class CredentialVisibility { HelperOnly, EnvVisible };
enum class HostStatus { Connected, Connecting, Disconnected, NeedsUpdate };
enum class NoteKind { Plan, Decision, Summary };
enum class RuleScope { Global, Repo, Folder };
enum class NoticeKind { PlanReady, ApprovalNeeded, AgentFinished, AgentFailed, CredentialsExpiring, SsoLoginNeeded, UpdateAvailable };
enum class UpdatePhase { Idle, Checking, Downloading, Installing };

SY_WIRE_ENUM(SourceKind, "jira", "github", "slack")
SY_WIRE_ENUM(AgentKind, "claude", "codex")
SY_WIRE_ENUM(WorkspaceKind, "worktree", "folder", "scratch")
SY_WIRE_ENUM(SessionState, "preparing", "planning", "waiting_on_me", "running", "review", "done", "failed")
SY_WIRE_ENUM(WaitingReason, "plan_ready", "approval", "question", "credentials_unavailable", "terminal", "interrupted")
SY_WIRE_ENUM(TerminalStatus, "none", "wanted", "live", "elsewhere")
SY_WIRE_ENUM(RuleMode, "allow", "ask", "block")
SY_WIRE_ENUM(Capability, "workspace_files", "local_commands", "files_outside_workspace", "git_push_own_branch",
             "open_draft_pr", "mark_pr_ready", "push_protected_or_merge", "aws_read", "aws_write_nonprod",
             "aws_write_prod", "terraform_plan", "terraform_apply", "use_credential_helpers", "read_raw_secrets",
             "write_back_comments", "network_outside_allowlist", "install_system_packages", "tamper_with_guardrails")
SY_WIRE_ENUM(ApprovalDecision, "once", "session", "always", "deny")
SY_WIRE_ENUM(AnsweredFrom, "app", "terminal")
SY_WIRE_ENUM(CredentialKind, "aws_role", "one_password", "keychain", "kwallet", "env", "secret_service")
SY_WIRE_ENUM(CredentialVisibility, "helper_only", "env_visible")
SY_WIRE_ENUM(HostStatus, "connected", "connecting", "disconnected", "needs_update")
SY_WIRE_ENUM(NoteKind, "plan", "decision", "summary")
SY_WIRE_ENUM(RuleScope, "global", "repo", "folder")
SY_WIRE_ENUM(NoticeKind, "plan_ready", "approval_needed", "agent_finished", "agent_failed", "credentials_expiring",
             "sso_login_needed", "update_available")
SY_WIRE_ENUM(UpdatePhase, "idle", "checking", "downloading", "installing")
SY_WIRE_ENUM(SuggestConfidence, "high", "medium", "low", "none")

template<class E> QString toWire(E value) { return WireNames<E>::names().at(int(value)); }
template<class E> std::optional<E> fromWire(const QString &text)
{
    const int index = WireNames<E>::names().indexOf(text);
    if (index < 0) return std::nullopt;
    return E(index);
}
template<class E> QStringList allWireValues() { return WireNames<E>::names(); }

/// The wire value of a field, or `fallback` when missing or unknown (clients must survive a newer daemon).
template<class E> E enumField(const QJsonObject &o, const char *key, E fallback)
{
    return fromWire<E>(o.value(QLatin1String(key)).toString()).value_or(fallback);
}

// ---- entities (model.rs) -------------------------------------------------------------------------

struct TokenUsage {
    quint64 inputTokens = 0, outputTokens = 0, cacheReadTokens = 0, cacheWriteTokens = 0;
    double estimatedCostUsd = 0;
    QStringList unpricedModels; // models seen with no price: their cost counts as 0, so the cost is a lower bound
    static TokenUsage fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct SourceItem {
    QString id;
    SourceKind source = SourceKind::Jira;
    QString externalId, url, title, body, status;
    bool seen = false, dismissed = false;
    QStringList changes;
    QString sessionId;
    QDateTime updatedAt;
    static std::optional<SourceItem> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

/// How the last run ended without the agent being finished (docs/api.md "Direct terminal").
struct Interruption {
    QString cause; // app_quit, terminal_closed, connection, core_lost, update, unknown (or one this app does not know)
    bool wasWorking = false;
    QDateTime at;
};

struct Session {
    QString id, name, sourceItemId;
    AgentKind agent = AgentKind::Claude;
    QString host;
    WorkspaceKind workspaceKind = WorkspaceKind::Scratch;
    QString path, repoPath, branch, baseBranch, graduatedTo, policy;
    QMap<Capability, RuleMode> overrides;
    SessionState state = SessionState::Preparing;
    std::optional<WaitingReason> waitingReason;
    QString prUrl;
    QDateTime createdAt, endedAt;
    TokenUsage usage;
    QStringList knownGaps;     // what the sandbox cannot cover, one short sentence each
    QStringList outsidePolicy; // repository hooks and MCP servers that run outside the policy
    bool usesLfs = false;      // large files are placeholders in this workspace
    QString failureReason;     // why the session is failed
    bool needsProjectConsent = false; // the owner must decide about outside_policy before the agent starts
    QStringList unreviewableFiles;    // project files that cannot be shown, with the reason; trust is then refused
    bool planFirst = false;           // the agent is gated until its plan is approved
    bool planApproved = false;        // set only by sessions.approve_plan
    QStringList extraFolders;         // folders the owner opened for this agent besides its workspace
    TerminalStatus terminal = TerminalStatus::None; // where the agent's terminal is; none from a Core that does not say
    std::optional<Interruption> interruption;
    QString lastMessage;              // the last message of the agent's latest turn
    QDateTime lastEventAt;
    QStringList otherAgents;          // other running agents that already had this agent's folder; information only
    static std::optional<Session> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};
/// Core does not bring back an agent that nobody used for three days: the owner starts it.
bool unusedForDays(const Session &session, const QDateTime &now);

struct CapabilityRule {
    RuleMode mode = RuleMode::Ask;
    bool approvable = true;
    static CapabilityRule fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct PolicyProfile {
    QString name;
    QMap<Capability, CapabilityRule> rules;
    QStringList mcpAllowlist; // exact MCP tool names, or a server prefix ending in *
    QJsonObject unknownRules; // capabilities a newer Core knows and this client does not; kept so saving never drops them
    QStringList networkAllowlist, protectedBranches, prodAwsProfiles, credentialBindings;
    static std::optional<PolicyProfile> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

/// Another gated part of the same command. Allowing the approval allows all of them.
struct ApprovalPart {
    QString capability, detail;
};

/// The folder that approving a write outside the workspace would open for the rest of the session (set by Core).
struct ApprovalFolder {
    QString path, name;
    bool isRepo = false, dirty = false;
    QString shownPath;        // `path` as it is shown: invisible characters written out. Never show `path` when it differs.
    QString access;           // what opening it means, as Core words it
    QString about;            // what a special folder is (the home folder, logins, ...); empty for an ordinary one
    QStringList otherAgents;  // running agents that work there or have it open; information only
    bool onlyWholeFolder = false; // the tool that asked cannot be allowed one file: offer the folder or deny
};

struct Approval {
    QString id, sessionId;
    Capability capability = Capability::WorkspaceFiles;
    QList<ApprovalPart> also; // other gated parts of the same command
    QString capabilityName; // raw wire value, also set for capabilities this client does not know
    QString detail;
    QDateTime requestedAt;
    std::optional<ApprovalDecision> decision;
    std::optional<AnsweredFrom> answeredFrom;
    QString note;
    QString warning; // what approving really opens, in the owner's words; empty when Core has none
    std::optional<ApprovalFolder> folder; // set when the only thing asked is writing outside the workspace of a local agent
    QDateTime decidedAt;
    bool pending() const { return !decision.has_value(); }
    static std::optional<Approval> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct CredentialBinding {
    QString name;
    CredentialKind kind = CredentialKind::AwsRole;
    QString reference;
    quint32 ttlSeconds = 900;
    CredentialVisibility visibility = CredentialVisibility::HelperOnly;
    QString envVar, awsSourceProfile, awsRegion;
    static std::optional<CredentialBinding> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct Host {
    QString name, sshTarget, daemonVersion;
    QString updateCommand; // only for needs_update: what the owner runs, sent by Core
    std::optional<QString> claudePath, codexPath; // chosen there; empty: found automatically; not set: an older Core
    HostStatus status = HostStatus::Disconnected;
    static std::optional<Host> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct RepoConfig {
    QString path, defaultBaseBranch, defaultPolicy, worktreeRoot;
    AgentKind defaultAgent = AgentKind::Claude;
    static std::optional<RepoConfig> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct Note {
    QString id, sessionId;
    NoteKind kind = NoteKind::Plan;
    QString body;
    bool exported = false;
    QDateTime createdAt;
    static std::optional<Note> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct RuleFile {
    RuleScope scope = RuleScope::Global;
    QString path;
    AgentKind agent = AgentKind::Claude;
    QString content;
    static std::optional<RuleFile> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct FinishSteps {
    bool openDraftPr = true, commentBack = true, removeWorktree = true, exportToObsidian = false;
    static FinishSteps fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct Settings {
    quint64 pollIntervalSeconds = 120;
    QString jiraBaseUrl, jiraEmail;
    QString jiraJql = QStringLiteral("assignee = currentUser() AND statusCategory != Done");
    QString slackTriggerEmoji = QStringLiteral("robot_face");
    QList<SourceKind> enabledSources;
    AgentKind defaultAgent = AgentKind::Claude;
    QString defaultPolicy = QStringLiteral("balanced");
    bool planFirstSourced = true, planFirstBlank = false;
    QString scratchRoot = QStringLiteral("~/switchyard/scratch");
    QString graduateRoot = QStringLiteral("~/IdeaProjects");
    FinishSteps finishDefaults;
    QString obsidianExportDir;
    bool checkForUpdates = true;
    bool suggestWorkspace = true; // ask Claude Code or Codex which repository a new agent needs
    /// New Claude Code agents can be followed and steered from claude.ai and the Claude app. None: this Core does not have
    /// the setting, so the app offers no switch for it.
    std::optional<bool> remoteControl;
    /// Everything Core sent, kept so a save returns the fields this app does not model (sandbox_agents, claude_path,
    /// codex_path, ...). Core fills a missing field with its default, so dropping one would reset the owner's choice.
    QJsonObject received;
    static Settings fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

// ---- usage history, machine load and the AI tools' files (docs/api.md, crates/proto insight.rs) -------

struct UsageEntry {
    QDate day;
    QString sessionId;
    QString model; // empty for days recorded before Core kept the model
    TokenUsage usage;
    static UsageEntry fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct UsageSession {
    QString id, name; // name is empty when Core has none (a deleted agent)
    std::optional<AgentKind> agent; // none when Core does not say
    QString repo; // empty for scratch folders
    std::optional<SessionState> state; // none when the session was discarded
    QDateTime createdAt, endedAt;
    std::optional<quint64> workedSeconds, waitedSeconds; // none when no state change was recorded
    quint32 approvalsAllowed = 0, approvalsDenied = 0;
    bool pullRequest = false;
    static UsageSession fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct UsageHistory {
    QDate from, to;
    QDateTime timesSince; // when Core began to record state changes
    QList<UsageEntry> entries;
    QList<UsageSession> sessions;
    static UsageHistory fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

/// A figure is none when the system does not report it. Never estimated, never shown as 0.
struct Load {
    std::optional<double> cpuPercent; // share of the whole computer, 0 to 100
    std::optional<quint64> memoryBytes;
    std::optional<double> diskBytesPerSecond, networkBytesPerSecond;
    static Load fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct MachinePoint {
    QDateTime at;
    Load total;
    QMap<QString, Load> sessions;
    static MachinePoint fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct ProcessGroup {
    QString name;
    quint32 count = 0;
    double cpuPercent = 0;
    quint64 memoryBytes = 0;
};

struct MachineSession {
    QString sessionId;
    QList<ProcessGroup> processes; // heaviest first
    quint32 processCount = 0;
    std::optional<quint64> folderBytes;
};

struct MachineDay {
    QDateTime since, busiestAt;
    double busiestCpuPercent = 0;
    quint64 peakMemoryBytes = 0;
    std::optional<quint64> agentsWrittenBytes;
};

enum class DockerState { Running, NotInstalled, NotRunning, NoAccess };
enum class ContainerRelation { OwnFolder, Repository, None };
enum class ContainerHealth { Healthy, Starting, Unhealthy, None };
SY_WIRE_ENUM(DockerState, "running", "not_installed", "not_running", "no_access")
SY_WIRE_ENUM(ContainerRelation, "own_folder", "repository", "none")
SY_WIRE_ENUM(ContainerHealth, "healthy", "starting", "unhealthy", "none")

/// A running container. Every text in it comes from images and Compose files: show it as plain text only.
struct MachineContainer {
    QString id, name, image;
    QString project, service; // Compose; empty when it has none
    QString sessionId;        // set exactly when `relation` is not None
    ContainerRelation relation = ContainerRelation::None;
    ContainerHealth health = ContainerHealth::None;
    Load load;
    std::optional<quint64> memoryLimitBytes; // none: no limit of its own
    QList<std::optional<double>> cpuHistory; // one per point of the machine history
    QStringList ports, mounts, volumes;
    QString folder;
    QDateTime startedAt;
    quint32 restarts = 0;
};

/// Docker on this computer. Everything but `state` is empty unless it is running.
struct DockerStatus {
    DockerState state = DockerState::NotRunning;
    QString name, version;
    std::optional<quint64> imagesBytes, volumesBytes;
    QList<MachineContainer> containers;
};

struct MachineStatus {
    quint32 cores = 0;
    quint64 memoryTotalBytes = 0;
    std::optional<quint64> diskFreeBytes;
    quint32 intervalSeconds = 10;
    QList<MachinePoint> history; // oldest first; the last one is "now"
    QList<MachineSession> sessions;
    std::optional<MachineDay> today;
    std::optional<DockerStatus> docker; // none from an older Core, and until Docker was looked at for the first time
    static MachineStatus fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

enum class ToolFileKind { Instructions, Agent, Command, Settings };
SY_WIRE_ENUM(ToolFileKind, "instructions", "agent", "command", "settings")

struct ToolFile {
    QString id;
    AgentKind agent = AgentKind::Claude;
    ToolFileKind kind = ToolFileKind::Instructions;
    QString name, path;
    bool exists = false;
    QDateTime modifiedAt;
    quint64 size = 0;
    QString problem; // why it cannot be read or saved, in the owner's words
    static ToolFile fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

/// The content can hold secrets: no Debug-style printing of it anywhere.
struct ToolFileContent {
    ToolFile file;
    QString content, revision; // revision empty when the file does not exist
    static ToolFileContent fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

/// A release newer than the installed version (model.rs AvailableUpdate).
struct AvailableUpdate {
    QString version;
    QString notes; // Markdown from the release page: untrusted text
    QString url;   // the release page
    QDateTime publishedAt;
    quint64 size = 0;
};

/// Result of `updates.*` and data of `update_changed` (model.rs UpdateStatus).
struct UpdateStatus {
    QString currentVersion; // of the running Core
    UpdatePhase phase = UpdatePhase::Idle;
    std::optional<AvailableUpdate> available;
    int progress = -1;      // percent while downloading, -1 when not given
    QString error;          // why the last check or install did not work
    QString blocker;        // why this copy cannot update itself; empty when it can
    QDateTime lastChecked;
    static UpdateStatus fromJson(const QJsonObject &o);
    QJsonObject toJson() const; // for the fake Core
};

// ---- rpc.rs ----------------------------------------------------------------------------------------

namespace method {
inline constexpr auto ExtensionsList = "extensions.list";
inline constexpr auto ExtensionsSetEnabled = "extensions.set_enabled";
inline constexpr auto ExtensionsInstall = "extensions.install";
inline constexpr auto ExtensionsUpdate = "extensions.update";
inline constexpr auto ExtensionsRemove = "extensions.remove";
inline constexpr auto MarketplacesList = "marketplaces.list";
inline constexpr auto MarketplacesAdd = "marketplaces.add";
inline constexpr auto MarketplacesRemove = "marketplaces.remove";
inline constexpr auto SystemPing = "system.ping";
inline constexpr auto EventsSubscribe = "events.subscribe";
inline constexpr auto AdminUnlock = "admin.unlock";
inline constexpr auto SessionsList = "sessions.list";
inline constexpr auto SessionsGet = "sessions.get";
inline constexpr auto SessionsCreate = "sessions.create";
inline constexpr auto SessionsAttachCommand = "sessions.attach_command";
inline constexpr auto SessionsApprovePlan = "sessions.approve_plan";
inline constexpr auto SessionsRequestPlanChanges = "sessions.request_plan_changes";
inline constexpr auto SessionsRetry = "sessions.retry";
inline constexpr auto SessionsFinish = "sessions.finish";
inline constexpr auto SessionsGraduate = "sessions.graduate";
inline constexpr auto SessionsDiscard = "sessions.discard";
inline constexpr auto SessionsRemove = "sessions.remove";
inline constexpr auto SessionsLinkSource = "sessions.link_source";
inline constexpr auto SessionsSetOverrides = "sessions.set_overrides";
inline constexpr auto SessionsBrief = "sessions.brief";
inline constexpr auto SessionsPlan = "sessions.plan";
inline constexpr auto SessionsDiff = "sessions.diff";
inline constexpr auto SessionsRules = "sessions.rules";
inline constexpr auto ApprovalsList = "approvals.list";
inline constexpr auto ApprovalsDecide = "approvals.decide";
inline constexpr auto InboxList = "inbox.list";
inline constexpr auto InboxRefresh = "inbox.refresh";
inline constexpr auto InboxMarkSeen = "inbox.mark_seen";
inline constexpr auto InboxDismiss = "inbox.dismiss";
inline constexpr auto PoliciesList = "policies.list";
inline constexpr auto PoliciesSave = "policies.save";
inline constexpr auto PoliciesDelete = "policies.delete";
inline constexpr auto AgentsPrograms = "agents.programs";
inline constexpr auto SettingsGet = "settings.get";
inline constexpr auto SettingsSave = "settings.save";
inline constexpr auto CredentialsList = "credentials.list";
inline constexpr auto CredentialsSave = "credentials.save";
inline constexpr auto CredentialsDelete = "credentials.delete";
inline constexpr auto HostsList = "hosts.list";
inline constexpr auto HostsAdd = "hosts.add";
inline constexpr auto HostsRemove = "hosts.remove";
inline constexpr auto ReposList = "repos.list";
inline constexpr auto ReposSave = "repos.save";
inline constexpr auto NotesList = "notes.list";
inline constexpr auto NotesExport = "notes.export";
inline constexpr auto UsageSummary = "usage.summary";
inline constexpr auto UsageHistoryCall = "usage.history";
inline constexpr auto MachineStatusCall = "machine.status";
inline constexpr auto ToolFilesList = "tool_files.list";
inline constexpr auto ToolFilesRead = "tool_files.read";
inline constexpr auto ToolFilesSave = "tool_files.save";
inline constexpr auto ExtensionsWarnings = "extensions.warnings";
inline constexpr auto ConnectorsList = "connectors.list";
inline constexpr auto ConnectorsSetToken = "connectors.set_token";
inline constexpr auto UpdatesStatus = "updates.status";
inline constexpr auto UpdatesCheck = "updates.check";
inline constexpr auto UpdatesInstall = "updates.install";
inline constexpr auto WorkspaceSuggest = "workspace.suggest";
inline constexpr auto RunsStopAll = "runs.stop_all";
inline constexpr auto TerminalsRegister = "terminals.register";
inline constexpr auto SessionsContinue = "sessions.continue";
} // namespace method

namespace error_code {
inline constexpr int Parse = -32700, MethodNotFound = -32601, InvalidParams = -32602, Internal = -32603;
inline constexpr int NotFound = -32001, AdminRequired = -32002, PolicyDenied = -32003;
inline constexpr int CredentialsUnavailable = -32004, Conflict = -32005;
/// Local, never sent by the daemon: the socket was not connected or dropped before the answer.
inline constexpr int Disconnected = -1;
} // namespace error_code

/// Methods that need `admin_token` (docs/api.md).
bool isAdminMethod(const QString &method);

struct Event {
    enum class Type { SessionChanged, SessionRemoved, ApprovalRequested, ApprovalDecided, InboxChanged, HostChanged, Notice, ExtensionsChanged, UpdateChanged, TerminalWanted };
    Type type = Type::Notice;
    Session session;     // SessionChanged
    Approval approval;   // ApprovalRequested, ApprovalDecided
    Host host;           // HostChanged
    QString id;          // SessionRemoved, TerminalWanted (the session)
    quint32 unseen = 0;  // InboxChanged
    NoticeKind noticeKind = NoticeKind::AgentFinished;
    QString title, body, sessionId; // Notice
    UpdateStatus update; // UpdateChanged
    static std::optional<Event> fromJson(const QJsonObject &o);
};

/// A repository on this computer that `workspace.suggest` proposes.
struct RepoCandidate {
    QString path, name;
};

/// docs/api.md "Suggested repository". Every field may be missing in the answer of another Core.
struct WorkspaceSuggestion {
    std::optional<RepoCandidate> primary;
    QList<RepoCandidate> also;
    SuggestConfidence confidence = SuggestConfidence::None;
    QString reason;  // one plain line from outside: show as text
    QString method;  // link, agent, none
    QString problem; // why no suggestion could be made; empty when there is none
    static WorkspaceSuggestion fromJson(const QJsonObject &o);
};

struct DecideApproval {
    QString id;
    ApprovalDecision decision = ApprovalDecision::Deny;
    AnsweredFrom answeredFrom = AnsweredFrom::App;
    QString note, adminToken;
    bool openFolder = false; // with `session` and an approval that has a folder: open that folder for the rest of the session
    QJsonObject toJson() const;
};

/// Builds a `CreateSession` params object. Empty strings are left out so the daemon applies its defaults.
struct CreateSessionRequest {
    QString name;
    WorkspaceKind workspace = WorkspaceKind::Scratch;
    QString repoPath, branch, baseBranch, folderPath; // worktree / folder fields
    QString sourceItemId, agent, policy, host, firstPrompt;
    QStringList extraFolders; // other folders the owner opens for this agent; never the main repository
    std::optional<bool> planFirst;
    std::optional<bool> remoteControl; // Claude only; none: Core uses its setting
    QMap<Capability, RuleMode> overrides;
    QJsonObject toJson() const;
};

QJsonObject overridesToJson(const QMap<Capability, RuleMode> &overrides);
QMap<Capability, RuleMode> overridesFromJson(const QJsonObject &o);
QDateTime parseTime(const QJsonValue &v);
QString formatTime(const QDateTime &t);

} // namespace sy
