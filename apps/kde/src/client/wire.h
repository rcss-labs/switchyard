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

enum class SourceKind { Jira, Github, Slack, Yumdrake, Aws };
/// Which tool an agent runs: its word on the wire, kept as it came. What Core calls it and what it can do is in
/// models/agentkinds.h.
class AgentKind {
public:
    AgentKind() : m_word(QStringLiteral("claude")) {}
    explicit AgentKind(const QString &word) : m_word(word) {}
    const QString &word() const { return m_word; }
    bool operator==(const AgentKind &) const = default;
    static const AgentKind Claude, Codex, Opencode;

private:
    QString m_word;
};
inline const AgentKind AgentKind::Claude{QStringLiteral("claude")};
inline const AgentKind AgentKind::Codex{QStringLiteral("codex")};
inline const AgentKind AgentKind::Opencode{QStringLiteral("opencode")};
enum class SuggestConfidence { High, Medium, Low, None };
enum class WorkspaceKind { Worktree, Folder, Scratch };
enum class SessionState { Preparing, WaitingOnMe, Running, Review, Done, Failed };
enum class WaitingReason { Question, Terminal, Interrupted };
enum class TerminalStatus { None, Wanted, Live, Elsewhere };
enum class HostStatus { Connected, Connecting, Disconnected, NeedsUpdate };
enum class NoteKind { Plan, Decision, Summary };
enum class RuleScope { Global, Repo, Folder };
enum class NoticeKind { AgentFinished, AgentFailed, CredentialUnavailable, UpdateAvailable, WaitingOnYou, ConnectorRefused,
                        PullRequestChecks, PullRequestReview, PullRequestReady, PullRequestMerged, AgentInCircles, AgentsSameFile, LimitNear, LimitReached, LimitContinued, LimitWaits, AgentOpened, ServerNeedsYou,
                        MeetingSoon, HoldSummary, RoutineProposed };
enum class UpdatePhase { Idle, Checking, Downloading, Installing };

SY_WIRE_ENUM(SourceKind, "jira", "github", "slack", "yumdrake", "aws")
SY_WIRE_ENUM(WorkspaceKind, "worktree", "folder", "scratch")
SY_WIRE_ENUM(SessionState, "preparing", "waiting_on_me", "running", "review", "done", "failed")
SY_WIRE_ENUM(WaitingReason, "question", "terminal", "interrupted")
SY_WIRE_ENUM(TerminalStatus, "none", "wanted", "live", "elsewhere")
SY_WIRE_ENUM(HostStatus, "connected", "connecting", "disconnected", "needs_update")
SY_WIRE_ENUM(NoteKind, "plan", "decision", "summary")
SY_WIRE_ENUM(RuleScope, "global", "repo", "folder")
SY_WIRE_ENUM(NoticeKind, "agent_finished", "agent_failed", "credential_unavailable",
             "update_available", "waiting_on_you", "connector_refused",
             "pull_request_checks", "pull_request_review", "pull_request_ready", "pull_request_merged",
             "agent_in_circles", "agents_same_file", "limit_near", "limit_reached", "limit_continued", "limit_waits",
             "agent_opened", "server_needs_you", "meeting_soon", "hold_summary", "routine_proposed")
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

// A kind is not one of a fixed list: any word is one.
inline QString toWire(const AgentKind &kind) { return kind.word(); }
template<> inline std::optional<AgentKind> fromWire<AgentKind>(const QString &word)
{
    if (word.isEmpty()) return std::nullopt;
    return AgentKind(word);
}
inline AgentKind enumField(const QJsonObject &o, const char *key, const AgentKind &fallback)
{
    return fromWire<AgentKind>(o.value(QLatin1String(key)).toString()).value_or(fallback);
}

// ---- entities (model.rs) -------------------------------------------------------------------------

struct TokenUsage {
    quint64 inputTokens = 0, outputTokens = 0, cacheReadTokens = 0, cacheWriteTokens = 0;
    double estimatedCostUsd = 0;
    QStringList unpricedModels; // models seen with no price: their cost counts as 0, so the cost is a lower bound
    static TokenUsage fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

/// How an item is named where its id is too long to read: a Yumdrake run is `#4812`, its id being `HOST[:PORT]/USER/NUMBER`.
/// An AWS item has no name of this kind: its id holds the account.
QString shortId(SourceKind source, const QString &externalId);

struct SourceItem {
    QString id;
    SourceKind source = SourceKind::Jira;
    QString externalId, url, title, body, status;
    bool seen = false, dismissed = false;
    QStringList changes;
    QString sessionId;
    QDateTime updatedAt;
    /// `detail` as Core sent it (ItemDetail); in a list only its type, chips and summary state. Empty: none.
    QJsonObject detail;
    static std::optional<SourceItem> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

/// How the last run ended without the agent being finished (docs/api.md "Direct terminal").
struct Interruption {
    QString cause; // app_quit, terminal_closed, connection, core_lost, update, unknown (or one this app does not know)
    bool wasWorking = false;
    QDateTime at;
};

struct QuestionOption { QString label, description; bool operator==(const QuestionOption &) const = default; };
struct ChoiceQuestion {
    QString question, header;
    bool multi = false;
    QList<QuestionOption> options;
    bool operator==(const ChoiceQuestion &) const = default;
};
/// `Session.question`: the oldest open question of an agent. `kind` is kept as it came, so that one from a newer
/// Core never hides the agent.
struct Question {
    QString id, kind, title, text, detail, from;
    QString dialog; // the terminal takes the answer only once this shows (Codex)
    QString dialogCommand; // the first line of the command that dialog must show; only for commands
    bool yesNo = false;
    /// Only parts of what is asked are known: no Yes is offered, in any place, and the terminal answers it.
    bool incomplete = false;
    /// A permission whose detail is one short line, shown whole: only then a Yes away from the full card.
    bool brief = false;
    QList<ChoiceQuestion> questions;
    int position = 1, count = 1;
    QDateTime askedAt;
    static std::optional<Question> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
    bool operator==(const Question &) const = default;
};

/// `Session.progress` (docs/api.md, "Progress"): the agent's own account of how far it is.
struct RunProgress {
    QDateTime workingSince, activityAt;
    int done = 0, total = 0;
    QString current, activity;
    bool hasList = false;
    static RunProgress fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
    bool operator==(const RunProgress &) const = default;
};

/// `Session.circles` (docs/api.md, "Circles"): the numbers; the app makes the sentence.
struct Circles {
    QDateTime since;
    QString kind, sample, command;
    int tries = 0, calls = 0, changedAfterTry = 0; ///< 0: not told
    static Circles fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
    bool operator==(const Circles &) const = default;
};

/// `Session.limit_stop`: the plan's limit stopped the agent.
struct LimitStop {
    QString agent, window;
    QDateTime resetsAt;
    int continued = 0;
    static LimitStop fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
    bool operator==(const LimitStop &) const = default;
};

/// `Session.switching.phase`: what a switch of the engine waits for or does now.
enum class SwitchPhase { Finishing, Stopping, Reading, Asks, Starting };
SY_WIRE_ENUM(SwitchPhase, "finishing", "stopping", "reading", "asks", "starting")

/// An engine of an agent that has a tab (`Session.engines`). The working engine's entry keeps only its agent and by_itself;
/// the other values are the session's own.
struct EngineTab {
    AgentKind agent;
    QString conversationId;
    QStringList earlierConversations;
    bool agentStarted = false;
    std::optional<QDateTime> pausedAt;
    std::optional<QDateTime> limitResetsAt;
    bool byItself = false;
    static EngineTab fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
    bool operator==(const EngineTab &) const = default;
};

/// A switch of the engine that is under way (`Session.switching`).
struct Switching {
    AgentKind to;
    SwitchPhase phase = SwitchPhase::Starting;
    QStringList gaps;
    bool byItself = false;
    /// None for a phase this app does not know: the switch is not shown then.
    static std::optional<Switching> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
    bool operator==(const Switching &) const = default;
};

/// One engine in the order of the switch at a limit, and whether it is used there.
struct EngineChoice {
    AgentKind agent;
    bool used = false;
    static EngineChoice fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
    bool operator==(const EngineChoice &) const = default;
};

/// The switch at a limit (`Settings.on_limit`, `Session.on_limit`): whether it is on, and the order of the engines.
struct OnLimit {
    bool on = false;
    /// A fresh install: all three engines used, in the order Claude Code, Codex, OpenCode.
    QList<EngineChoice> order;
    OnLimit();
    static OnLimit fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
    bool operator==(const OnLimit &) const = default;
};

/// One engine that a switch can go to (`sessions.switch_options`).
struct SwitchOption {
    AgentKind agent;
    bool available = false;
    QString reason, warning;
    bool hasTab = false;
    bool limitReached = false;
    std::optional<QDateTime> resetsAt;
    static SwitchOption fromJson(const QJsonObject &o);
    bool operator==(const SwitchOption &) const = default;
};

/// Who opened an agent (Core's opened_by): the name of the agent that opened it, empty when it was opened in an app or a shell.
struct OpenedBy {
    QString agent, host;
};

/// The routine that started an agent, and its run (Session.routine).
struct SessionRoutine {
    QString id, name, runId;
    bool operator==(const SessionRoutine &) const = default;
};

struct Session {
    QString id, name, sourceItemId;
    AgentKind agent = AgentKind::Claude;
    QString host;
    WorkspaceKind workspaceKind = WorkspaceKind::Scratch;
    QString path, repoPath, branch, baseBranch, graduatedTo;
    SessionState state = SessionState::Preparing;
    std::optional<WaitingReason> waitingReason;
    QString prUrl;
    bool pullNeedsYou = false; // Core: its pull request waits for the owner
    QDateTime createdAt, endedAt;
    TokenUsage usage;
    QString failureReason;     // why the session is failed
    TerminalStatus terminal = TerminalStatus::None; // where the agent's terminal is; none from a Core that does not say
    std::optional<Interruption> interruption;
    QString lastMessage;              // the last message of the agent's latest turn
    QDateTime lastEventAt;
    std::optional<Question> question;  // what the agent asks; none from a Core that does not say
    QStringList otherAgents;          // other running agents that already had this agent's folder; information only
    std::optional<OpenedBy> openedBy;  // none from a Core that does not say
    std::optional<SessionRoutine> routine;
    QDateTime copyRemovedAt; ///< its copy of the code was freed
    bool pinned = false;              // pinned by the owner (sessions.pin)
    std::optional<RunProgress> progress; // none from a Core without the capability
    std::optional<Circles> circles;      // the agent seems to go in circles
    bool circlesQuiet = false;           // "It is fine"
    int collisions = 0;                  // cards of two agents on one file that are not quiet
    std::optional<LimitStop> limitStop;
    QList<EngineTab> engines;        ///< one per engine, in order of first use; empty while the agent has one engine
    std::optional<Switching> switching;
    std::optional<OnLimit> onLimit;  ///< none while the agent follows Settings
    // Instruments on agents (docs/api.md): kept as Core sent them.
    std::optional<QJsonObject> files;   ///< {read, changed}
    int running = 0;                    ///< servers left running; left out when none
    std::optional<QJsonObject> account; ///< Account
    static std::optional<Session> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};
/// Core does not bring back an agent that nobody used for three days: the owner starts it.
bool unusedForDays(const Session &session, const QDateTime &now);

struct CredentialBinding {
    QString name;
    /// aws_role, one_password, aws_secrets_manager, keychain, kwallet, secret_service, env; a kind this app does not know is
    /// kept as it came, so it is shown and saved back unchanged.
    QString kind;
    QString reference;
    quint32 ttlSeconds = 900;
    QString envVar, awsSourceProfile, awsRegion;
    static std::optional<CredentialBinding> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct Host {
    QString name, sshTarget, daemonVersion;
    QString updateCommand; // only for needs_update: what the owner runs, sent by Core
    std::optional<QString> claudePath, codexPath; // chosen there; empty: found automatically; not set: an older Core
    std::optional<QString> opencodePath;          // as the two above; Core leaves it out when empty
    HostStatus status = HostStatus::Disconnected;
    static std::optional<Host> fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

struct RepoConfig {
    QString path, defaultBaseBranch, worktreeRoot;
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

/// "Desktop search" in docs/api.md: what reaches the desktop's own search.
struct LauncherSettings {
    bool agents = true;
    bool inbox = false;
};

struct Settings {
    quint64 pollIntervalSeconds = 120;
    QString jiraBaseUrl, jiraEmail;
    QString jiraJql = QStringLiteral("assignee = currentUser() AND statusCategory != Done");
    QString slackTriggerEmoji = QStringLiteral("robot_face");
    QList<SourceKind> enabledSources;
    AgentKind defaultAgent = AgentKind::Claude;
    QString scratchRoot = QStringLiteral("~/switchyard/scratch");
    QString graduateRoot = QStringLiteral("~/IdeaProjects");
    FinishSteps finishDefaults;
    QString obsidianExportDir;
    bool checkForUpdates = true;
    bool suggestWorkspace = true; // ask Claude Code or Codex which repository a new agent needs
    /// New Claude Code agents can be followed and steered from claude.ai and the Claude app. None: this Core does not have
    /// the setting, so the app offers no switch for it.
    std::optional<bool> remoteControl;
    /// Failed Yumdrake runs of everybody, not only the owner's. None: this Core does not have the choice.
    /// `yumdrake_everyone_since` is Core's own and only passes through `received`.
    std::optional<bool> yumdrakeEveryone;
    /// Everything Core sent, kept so a save returns the fields this app does not model (claude_path, codex_path, ...). Core fills a missing field with its default, so dropping one would reset the owner's choice.
    QJsonObject received;
    /// The server of both Yumdrake logins; empty when there is none.
    QString yumdrakeUrl;
    /// "Tell agents how to open other agents". None: this Core does not have the setting.
    std::optional<bool> teachOpenAgents;
    /// None: this Core has no desktop search.
    std::optional<LauncherSettings> launcher;
    /// The switch at a limit for every agent that follows Settings.
    std::optional<OnLimit> onLimit; ///< none from a Core that does not switch engines
    static Settings fromJson(const QJsonObject &o);
    QJsonObject toJson() const;
};

// ---- usage history, machine load and the AI tools' files (docs/api.md, crates/proto insight.rs) -------

struct UsageEntry {
    QDate day;
    QString sessionId;
    QString model; // empty for days recorded before Core kept the model
    std::optional<AgentKind> agent; // none: the engine of the session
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
inline constexpr auto SessionsPin = "sessions.pin";
inline constexpr auto SessionsProgress = "sessions.progress";
inline constexpr auto SessionsTell = "sessions.tell";
inline constexpr auto SessionsCircles = "sessions.circles";
inline constexpr auto SessionsCirclesQuiet = "sessions.circles_quiet";
inline constexpr auto LimitsGet = "limits.get";
inline constexpr auto SessionsSwitchOptions = "sessions.switch_options";
inline constexpr auto SessionsSwitchEngine = "sessions.switch_engine";
inline constexpr auto SessionsSwitchCancel = "sessions.switch_cancel";
inline constexpr auto SessionsConversation = "sessions.conversation";
inline constexpr auto SessionsOnLimit = "sessions.on_limit";
inline constexpr auto TerminalsTyped = "terminals.typed";
inline constexpr auto CollisionsList = "collisions.list";
inline constexpr auto CollisionsNotes = "collisions.notes";
inline constexpr auto CollisionsDiff = "collisions.diff";
inline constexpr auto CollisionsQuiet = "collisions.quiet";
inline constexpr auto ProjectsList = "projects.list";
inline constexpr auto ProjectsSetColor = "projects.set_color";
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
inline constexpr auto SessionsList = "sessions.list";
inline constexpr auto SessionsGet = "sessions.get";
inline constexpr auto SessionsCreate = "sessions.create";
inline constexpr auto SessionsAttachCommand = "sessions.attach_command";
inline constexpr auto SessionsRetry = "sessions.retry";
inline constexpr auto SessionsFinish = "sessions.finish";
inline constexpr auto SessionsGraduate = "sessions.graduate";
inline constexpr auto SessionsDiscard = "sessions.discard";
inline constexpr auto SessionsRemove = "sessions.remove";
inline constexpr auto SessionsLinkSource = "sessions.link_source";
inline constexpr auto SessionsBrief = "sessions.brief";
inline constexpr auto SessionsDiff = "sessions.diff";
inline constexpr auto SessionsRules = "sessions.rules";
inline constexpr auto InboxList = "inbox.list";
inline constexpr auto InboxOpen = "inbox.open";
inline constexpr auto InboxDigest = "inbox.digest";
inline constexpr auto InboxRefresh = "inbox.refresh";
inline constexpr auto InboxMarkSeen = "inbox.mark_seen";
inline constexpr auto InboxDismiss = "inbox.dismiss";
inline constexpr auto InboxDismissMany = "inbox.dismiss_many";
inline constexpr auto AgentsPrograms = "agents.programs";
inline constexpr auto AgentsKinds = "agents.kinds";
inline constexpr auto SettingsGet = "settings.get";
inline constexpr auto SettingsSave = "settings.save";
inline constexpr auto TelemetryStatus = "telemetry.status";
inline constexpr auto TelemetryPreview = "telemetry.preview";
inline constexpr auto TelemetryTest = "telemetry.test";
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
inline constexpr auto ConnectorsConnect = "connectors.connect";
inline constexpr auto ConnectorsCheck = "connectors.check";
inline constexpr auto ConnectorsDisconnect = "connectors.disconnect";
inline constexpr auto ConnectorsTestQuery = "connectors.test_query";
inline constexpr auto AwsProfiles = "aws.profiles";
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
inline constexpr int NotFound = -32001;
inline constexpr int CredentialsUnavailable = -32004, Conflict = -32005;
/// sessions.answer: that question is not open any more; no hook waits for it.
inline constexpr int QuestionGone = -32009, NoHook = -32010;
/// connectors.*: the service does not accept what was sent (data.field, data.reason); it cannot be reached.
inline constexpr int ConnectorRefused = -32011, ConnectorUnreachable = -32012;
/// Local, never sent by the daemon: the socket was not connected or dropped before the answer.
inline constexpr int Disconnected = -1;
} // namespace error_code

struct Event {
    enum class Type { SessionChanged, SessionRemoved, InboxChanged, HostChanged, Notice, ExtensionsChanged, UpdateChanged, TerminalWanted, ConnectorsChanged, ProjectsChanged, TemplatesChanged, PullRequestChanged, SearchIndexChanged, TicketCheckChanged, TeachChanged, CollisionsChanged, LimitsChanged, PlanChanged, TunnelsChanged, LogChanged, LogFilterChanged, TerminalType, CopiesChanged, BranchesChanged, RunningChanged, ToolboxChanged, BundleChanged, ServersChanged, CalendarChanged, HoldChanged, SavedServersChanged, RoutinesChanged, BoardsChanged };
    Type type = Type::Notice;
    Session session;     // SessionChanged
    Host host;           // HostChanged
    QString id;          // SessionRemoved, TerminalWanted (the session)
    quint32 unseen = 0;  // InboxChanged
    NoticeKind noticeKind = NoticeKind::AgentFinished;
    QString title, body, sessionId; // Notice
    QString connector;              // a connector_refused notice; an older Core sends none
    QString questionId;             // a waiting_on_you notice while a question is open
    UpdateStatus update; // UpdateChanged
    QJsonObject data;    // PullRequestChanged (`PullView`), SearchIndexChanged, TicketCheckChanged, TeachChanged, CopiesChanged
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

/// Builds a `CreateSession` params object. Empty strings are left out so the daemon applies its defaults.
struct CreateSessionRequest {
    QString name;
    WorkspaceKind workspace = WorkspaceKind::Scratch;
    QString repoPath, branch, baseBranch, folderPath; // worktree / folder fields
    QString sourceItemId, agent, host, firstPrompt;
    std::optional<bool> remoteControl; // Claude only; none: Core uses its setting
    QStringList attachments;           // absolute paths on Core's computer (capability "attachments")
    QStringList bundles;               // archives Core unpacks before the agent starts (capability "bundles")
    QJsonObject toJson() const;
};

QDateTime parseTime(const QJsonValue &v);
QString formatTime(const QDateTime &t);

} // namespace sy
