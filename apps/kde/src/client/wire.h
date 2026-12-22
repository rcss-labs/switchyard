// Hand-mirrored wire types of crates/proto (model.rs and rpc.rs). Field names and enum values are
// snake_case on the wire. Optional strings are empty QStrings when null or absent.
#pragma once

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
enum class WorkspaceKind { Worktree, Folder, Scratch };
enum class SessionState { Preparing, Planning, WaitingOnMe, Running, Review, Done, Failed };
enum class WaitingReason { PlanReady, Approval, Question, CredentialsUnavailable };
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
enum class HostStatus { Connected, Connecting, Disconnected };
enum class NoteKind { Plan, Decision, Summary };
enum class RuleScope { Global, Repo, Folder };
enum class NoticeKind { PlanReady, ApprovalNeeded, AgentFinished, AgentFailed, CredentialsExpiring, SsoLoginNeeded, UpdateAvailable };
enum class UpdatePhase { Idle, Checking, Downloading, Installing };

SY_WIRE_ENUM(SourceKind, "jira", "github", "slack")
SY_WIRE_ENUM(AgentKind, "claude", "codex")
SY_WIRE_ENUM(WorkspaceKind, "worktree", "folder", "scratch")
SY_WIRE_ENUM(SessionState, "preparing", "planning", "waiting_on_me", "running", "review", "done", "failed")
SY_WIRE_ENUM(WaitingReason, "plan_ready", "approval", "question", "credentials_unavailable")
SY_WIRE_ENUM(RuleMode, "allow", "ask", "block")
SY_WIRE_ENUM(Capability, "workspace_files", "local_commands", "files_outside_workspace", "git_push_own_branch",
             "open_draft_pr", "mark_pr_ready", "push_protected_or_merge", "aws_read", "aws_write_nonprod",
             "aws_write_prod", "terraform_plan", "terraform_apply", "use_credential_helpers", "read_raw_secrets",
             "write_back_comments", "network_outside_allowlist", "install_system_packages", "tamper_with_guardrails")
SY_WIRE_ENUM(ApprovalDecision, "once", "session", "always", "deny")
SY_WIRE_ENUM(AnsweredFrom, "app", "terminal")
SY_WIRE_ENUM(CredentialKind, "aws_role", "one_password", "keychain", "kwallet", "env", "secret_service")
SY_WIRE_ENUM(CredentialVisibility, "helper_only", "env_visible")
SY_WIRE_ENUM(HostStatus, "connected", "connecting", "disconnected")
SY_WIRE_ENUM(NoteKind, "plan", "decision", "summary")
SY_WIRE_ENUM(RuleScope, "global", "repo", "folder")
SY_WIRE_ENUM(NoticeKind, "plan_ready", "approval_needed", "agent_finished", "agent_failed", "credentials_expiring",
             "sso_login_needed", "update_available")
SY_WIRE_ENUM(UpdatePhase, "idle", "checking", "downloading", "installing")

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

struct Session {
    QString id, name, sourceItemId;
    AgentKind agent = AgentKind::Claude;
    QString host;
    WorkspaceKind workspaceKind = WorkspaceKind::Scratch;
    QString path, repoPath, branch, baseBranch, graduatedTo, tmuxTarget, policy;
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
    static std::optional<Session> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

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
    /// Everything Core sent, kept so a save returns the fields this app does not model (sandbox_agents, claude_path,
    /// codex_path, ...). Core fills a missing field with its default, so dropping one would reset the owner's choice.
    QJsonObject received;
    static Settings fromJson(const QJsonObject &o);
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
inline constexpr auto ConnectorsList = "connectors.list";
inline constexpr auto ConnectorsSetToken = "connectors.set_token";
inline constexpr auto UpdatesStatus = "updates.status";
inline constexpr auto UpdatesCheck = "updates.check";
inline constexpr auto UpdatesInstall = "updates.install";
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
    enum class Type { SessionChanged, SessionRemoved, ApprovalRequested, ApprovalDecided, InboxChanged, HostChanged, Notice, ExtensionsChanged, UpdateChanged };
    Type type = Type::Notice;
    Session session;     // SessionChanged
    Approval approval;   // ApprovalRequested, ApprovalDecided
    Host host;           // HostChanged
    QString id;          // SessionRemoved
    quint32 unseen = 0;  // InboxChanged
    NoticeKind noticeKind = NoticeKind::AgentFinished;
    QString title, body, sessionId; // Notice
    UpdateStatus update; // UpdateChanged
    static std::optional<Event> fromJson(const QJsonObject &o);
};

struct DecideApproval {
    QString id;
    ApprovalDecision decision = ApprovalDecision::Deny;
    AnsweredFrom answeredFrom = AnsweredFrom::App;
    QString note, adminToken;
    QJsonObject toJson() const;
};

/// Builds a `CreateSession` params object. Empty strings are left out so the daemon applies its defaults.
struct CreateSessionRequest {
    QString name;
    WorkspaceKind workspace = WorkspaceKind::Scratch;
    QString repoPath, branch, baseBranch, folderPath; // worktree / folder fields
    QString sourceItemId, agent, policy, host, firstPrompt;
    std::optional<bool> planFirst;
    QMap<Capability, RuleMode> overrides;
    QJsonObject toJson() const;
};

QJsonObject overridesToJson(const QMap<Capability, RuleMode> &overrides);
QMap<Capability, RuleMode> overridesFromJson(const QJsonObject &o);
QDateTime parseTime(const QJsonValue &v);
QString formatTime(const QDateTime &t);

} // namespace sy
