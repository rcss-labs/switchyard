// A stateful fake Switchyard Core: implements docs/api.md on top of FakeServer with in-memory data.
#pragma once
#include <QPointer>
#include <QSet>
#include <QLocalSocket>

#include <QMap>

#include "client/wire.h"
#include "fakeserver.h"

class FakeDaemon : public QObject {
    Q_OBJECT
public:
    explicit FakeDaemon(FakeServer &server, QObject *parent = nullptr);

    /// Demo data for screenshots and the manual fake-core tool.
    void seedDemo();

    static constexpr auto kAdminToken = "fake-admin-token";

    QMap<QString, sy::Session> sessions;
    QMap<QString, sy::SourceItem> inbox;
    QMap<QString, sy::Approval> approvals;
    QMap<QString, sy::Host> hosts;
    QMap<QString, sy::PolicyProfile> policies;
    QMap<QString, sy::CredentialBinding> credentials;
    QMap<QString, sy::RepoConfig> repos;
    QList<sy::Note> notes;
    sy::Settings settings;
    QMap<QString, QString> briefs, plans, diffs;
    QList<sy::RuleFile> rules;
    /// Like Core offering a resume to a registered client: the session a client says is on screen gets `terminal_wanted`
    /// (once) when it is running, planning or waiting on the owner. Tests turn it off to start terminals themselves.
    bool offerOnScreen = true;
    QSet<QString> offered;
    QStringList attachArgv{"sh", "-c", "echo fake agent; exec sleep 100000"};
    QStringList inboxRefreshErrors;
    QMap<QString, bool> connectors{{"jira", false}, {"github", false}, {"slack", false}, {"op-service-account", false}};
    QMap<QString, QString> receivedTokens; // what Core would have stored; tests assert the app sent it once
    QStringList unpricedModels;
    bool refuseAdminUnlock = false;
    // Skills and plugins (docs/api.md "Skills and plugins"). Plain JSON, shaped like proto::Extension etc.
    QList<QJsonObject> extensions, availablePlugins, marketplaces;
    QMap<QString, QString> extensionMarkdown;
    QMap<QString, QStringList> extensionFiles;

    // What `policies.known_gaps {agent, host?}` answers per agent; `knownGapsMethod` false makes it "method not found" (an older Core).
    QMap<QString, QStringList> knownGapsByAgent{
        {"claude", {"The sandbox cannot limit network access on this host."}},
        {"codex", {"Codex's own sandbox is not used; only the policy gate applies."}}};
    bool knownGapsMethod = true;
    // sessions.remove (docs/api.md "Removing sessions"). False answers "method not found" (an older Core).
    // `liveAgentIds` are agents whose process is still running: they are kept, with a reason.
    bool removeMethod = true;
    QSet<QString> liveAgentIds;
    // agents.programs (docs/api.md "Finding the agent programs"). `missingPrograms` lists agents ("claude", "codex") that
    // are not found; `brokenPrograms` lists set paths that no longer work (the call reports a problem, the save of
    // such a path is refused).
    bool programsMethod = true;
    QStringList missingPrograms, brokenPrograms;
    // Usage history, machine load and the AI tools' files (docs/api.md). The data is sample data, built for the
    // demo and the tests only. A false switch answers "method not found" (an older Core).
    bool usageHistoryMethod = true, machineMethod = true, toolFilesMethod = true, extensionWarningsMethod = true;
    QList<sy::UsageEntry> usageEntries;
    QList<sy::UsageSession> usageSessions;
    QDateTime usageTimesSince;
    bool machineEmpty = false;      // Core just started: no sample yet
    /// What machine.status says about Docker; none is an older Core. A container without `cpuHistory` gets a sample one.
    std::optional<sy::DockerStatus> docker;
    int machineCalls = 0, usageCalls = 0;
    QString lastMachinePeriod;
    QStringList warnings;           // what extensions.warnings answers
    struct ToolFileData { sy::ToolFile file; QString content; int revision = 1; };
    QMap<QString, ToolFileData> toolFiles;
    QString toolSaveRefusal;        // when set, tool_files.save is refused with this message (-32602)
    /// Another program changed the file on disk: the next save with the old revision is a conflict.
    void changeToolFileOnDisk(const QString &id, const QString &content);
    sy::MachineStatus machineStatus(const QString &period) const;
    sy::UsageHistory usageHistory(int days) const;

    // workspace.suggest (docs/api.md "Suggested repository"). `suggestions` is keyed by a source item id; typed text
    // gets the entry whose key it contains (case does not matter), else `noSuggestion`. A false switch answers
    // "method not found" (an older Core); `suggestDeferred` holds the answers until the test releases them, so the
    // "still looking" state can be seen. `suggestAsked` is what the app sent.
    bool suggestMethod = true, suggestDeferred = false;
    QMap<QString, QJsonObject> suggestions;
    QJsonObject noSuggestion;
    QList<QJsonObject> suggestAsked;
    QJsonObject lastCreate, lastDecide; // the params of the last sessions.create and approvals.decide

    // Direct terminal (docs/api.md "Direct terminal"). `capabilities` is what system.ping answers: empty is an older Core
    // (tests clear it for that),
    // which also answers -32601 to the methods below. `stopAllDefer` holds the answer of runs.stop_all until the test
    // releases it. The lists are what the app sent.
    QStringList capabilities{"direct_terminal"};
    bool stopAllDefer = false;
    QList<QJsonObject> registered, stopAllCalls, continueCalls;
    // Runs, as `yard run` talks to Core: runs.claim answers `launch` (a Launch, docs/api.md) and the claiming connection is
    // the run's connection; runs.started and runs.exited are recorded. runs.stop_all sends `stop` to every live run and
    // answers when each has reported runs.exited.
    QJsonObject launch;
    QList<QJsonObject> claims, startedRuns, exitedRuns;
    QMap<QString, QPointer<QLocalSocket>> runLinks; // session id -> its run's connection, while live
    /// Push `terminal_wanted` for a session and mark it as waiting for a terminal.
    void wantTerminal(const QString &sessionId);

    /// The params of the last `sessions.retry`, to check what the app asked for.
    QJsonObject lastRetry;

    // Updates (docs/api.md "Updates"). `update` is what updates.status answers; updates.install walks it through
    // downloading and installing, then either finishes (Core restarts as the new version) or is cancelled.
    sy::UpdateStatus update;
    bool updatesMethods = true;          // false: "method not found" (an older Core)
    QString installOutcome = "success";  // "success", "cancelled", or "hold" (stay in installing until finishInstall)
    int updateStepMs = 20;               // time between progress steps
    int restartGapMs = 0;                // how long the socket stays closed while Core "restarts"
    QString lastInstallVersion;
    QJsonObject lastInstallParams;
    QString installRefusal; // when set, updates.install answers -32005 with it, whatever the params
    /// A newer release is on offer. `url` is the release page.
    void offerUpdate(const QString &version, const QString &notes = "- Faster start\n- Fixes", const QString &url = "https://github.com/rcss-labs/switchyard/releases/tag/v");
    void pushUpdate();                   // push update_changed with `update`
    void finishInstall(bool success);    // the end of the installing phase
    void pushNotice(const QString &kind, const QString &title, const QString &body);

    void setDiff(const QString &sessionId, const QString &patch) { diffs[sessionId] = patch; }

    /// Change a session and push `session_changed`.
    void setState(const QString &id, sy::SessionState state, std::optional<sy::WaitingReason> reason = std::nullopt);
    void addApproval(const sy::Approval &approval); // pushes approval_requested, moves the agent to waiting
    /// A sample request to write outside the workspace. `kind`: "plain" (a clean repository), "dirty", "home" (the home folder, with
    /// the sentence about it), "agents" (other agents have it open) or "whole" (only the whole folder can be allowed).
    static sy::Approval folderApproval(const QString &kind, const QString &id, const QString &sessionId);
    void pushSession(const sy::Session &session);

private:
    FakeReply requireAdmin(const QJsonObject &params, const std::function<FakeReply()> &then);
    FakeReply withSession(const QJsonObject &params, const std::function<FakeReply(sy::Session &)> &then);
    void install();
    void stepInstall(int percent);
    int m_nextId = 100;
    FakeServer &m_server;
};
