// A stateful fake Switchyard Core: implements docs/api.md on top of FakeServer with in-memory data.
#pragma once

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
    /// The params of the last `sessions.retry`, to check what the app asked for.
    QJsonObject lastRetry;

    void setDiff(const QString &sessionId, const QString &patch) { diffs[sessionId] = patch; }

    /// Change a session and push `session_changed`.
    void setState(const QString &id, sy::SessionState state, std::optional<sy::WaitingReason> reason = std::nullopt);
    void addApproval(const sy::Approval &approval); // pushes approval_requested, moves the agent to waiting
    void pushSession(const sy::Session &session);

private:
    FakeReply requireAdmin(const QJsonObject &params, const std::function<FakeReply()> &then);
    FakeReply withSession(const QJsonObject &params, const std::function<FakeReply(sy::Session &)> &then);
    void install();
    int m_nextId = 100;
    FakeServer &m_server;
};
