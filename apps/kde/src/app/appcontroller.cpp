#include "appcontroller.h"

#include <utility>

#include <QCoreApplication>
#include <QDesktopServices>
#include <QLocale>
#include <QVersionNumber>
#include <QUrl>

#include "client/markdown.h"

#include <QJSEngine>
#include <QJsonDocument>

using namespace sy;

namespace {
bool isLocalHost(const QString &host) { return host.isEmpty() || host == QLatin1String("local"); }
QString wireString(const QVariantMap &m, const char *key) { return m.value(QLatin1String(key)).toString(); }
RpcResult localFailure(const QString &message)
{
    RpcResult r;
    r.errorCode = error_code::Disconnected;
    r.errorMessage = message;
    return r;
}
} // namespace

AppController::AppController(QObject *parent)
    : QObject(parent), m_systemOpener(systemLinkOpener()), m_opener(m_systemOpener.get()),
      m_usageHistory([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }),
      m_machine([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
                [this](const QString &id) { return m_agents.find(id); }),
      m_toolFiles([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }),
      m_suggest([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); })
{
    m_agentsFiltered.setSourceModel(&m_agents);
    m_agentsFiltered.setSearchRoles({"name", "branch", "host"});
    m_inboxFiltered.setSourceModel(&m_inbox);
    m_inboxFiltered.setSearchRoles({"title", "externalId", "status"});
    m_inboxFiltered.setFilters({{"dismissed", false}});
    m_approvalsFiltered.setSourceModel(&m_approvals);
    m_approvalsFiltered.setFilters({{"sessionId", QString()}});

    m_appVersion = QCoreApplication::applicationVersion();
    m_executablePath = installedExecutablePath(QCoreApplication::applicationFilePath());
    m_restartingTimer.setSingleShot(true);
    connect(&m_restartingTimer, &QTimer::timeout, this, [this] { setRestarting(false); });
    connect(&m_client, &CoreClient::stateChanged, this, [this] {
        if (m_client.state() == CoreClient::State::Connected) {
            setRestarting(false);
        } else if (m_installingWhileConnected && !m_restarting) {
            // The installer replaces Core, so the drop is expected: for a while it is a restart, not an outage.
            m_installingWhileConnected = false;
            setRestarting(true);
        }
        Q_EMIT connectionStateChanged();
        Q_EMIT updateChanged(); // the banner is only for a connected Core
        if (m_client.state() == CoreClient::State::Disconnected) { m_adminToken.clear(); Q_EMIT adminChanged(); }
    });
    connect(&m_client, &CoreClient::ready, this, &AppController::onReady);
    connect(&m_client, &CoreClient::eventReceived, this, &AppController::onEvent);
    m_adminTimer.setSingleShot(true);
    connect(&m_adminTimer, &QTimer::timeout, this, [this] { m_adminToken.clear(); Q_EMIT adminChanged(); });
}

AppController::~AppController() = default;

void AppController::setAuthenticator(AdminAuthenticator *authenticator) { m_authenticator = authenticator; }

void AppController::connectToCore(const QString &socketPath)
{
    if (!socketPath.isEmpty()) m_client.setSocketPath(socketPath);
    m_client.start();
}

QString AppController::connectionState() const
{
    switch (m_client.state()) {
    case CoreClient::State::Connected: return QStringLiteral("connected");
    case CoreClient::State::Connecting: return QStringLiteral("connecting");
    case CoreClient::State::Disconnected: return QStringLiteral("disconnected");
    }
    return {};
}

// ---- loading ------------------------------------------------------------------------------------------

void AppController::setLoadError(const QString &area, const QString &message)
{
    if (message.isEmpty() ? !m_loadErrors.contains(area) : m_loadErrors.value(area) == message) return;
    if (message.isEmpty()) m_loadErrors.remove(area); else m_loadErrors.insert(area, message);
    Q_EMIT loadErrorsChanged();
}

void AppController::load(const char *method, const QString &area, QJsonObject params, std::function<void(const QJsonValue &)> apply)
{
    m_client.call(QLatin1String(method), params, this, [this, area, apply](const RpcResult &r) {
        if (!r.ok) { setLoadError(area, r.errorMessage); return; }
        setLoadError(area, {});
        apply(r.result);
    });
}

void AppController::onReady()
{
    registerTerminalHost();
    // A screen that is on show asks again after a reconnect; the others ask when they are opened.
    if (m_section == QLatin1String("usage")) m_usageHistory.refresh();
    if (m_machine.active()) m_machine.refresh();
    m_reconnectedAfterInstall = m_installRequested && m_sawInstalling;
    refreshAll();
}

void AppController::refreshAll()
{
    probeRemoveSupport();
    load(method::SessionsList, "agents", {}, [this](const QJsonValue &v) {
        QList<Session> list;
        for (const auto &x : v.toArray()) if (const auto s = Session::fromJson(x.toObject())) list << *s;
        m_agents.setAll(list);
        if (!m_selected.isEmpty() && !m_agents.find(m_selected)) { m_selected.clear(); Q_EMIT selectedAgentChanged(); }
        emitCounts();
        Q_EMIT selectedAgentChanged();
        restoreView();
    });
    load(method::ApprovalsList, "approvals", {}, [this](const QJsonValue &v) {
        QList<Approval> list;
        for (const auto &x : v.toArray()) if (const auto a = Approval::fromJson(x.toObject())) list << *a;
        m_approvals.setAll(list);
        emitCounts();
        Q_EMIT selectedAgentChanged();
    });
    refreshInbox();
    load(method::HostsList, "hosts", {}, [this](const QJsonValue &v) {
        QList<Host> list;
        for (const auto &x : v.toArray()) if (const auto h = Host::fromJson(x.toObject())) list << *h;
        m_hosts.setAll(list);
        Q_EMIT configChanged();
    });
    load(method::PoliciesList, "policies", {}, [this](const QJsonValue &v) {
        m_policies.clear();
        for (const auto &x : v.toArray()) if (const auto p = PolicyProfile::fromJson(x.toObject())) m_policies.insert(p->name, *p);
        Q_EMIT configChanged();
    });
    load(method::ReposList, "repos", {}, [this](const QJsonValue &v) {
        m_repos.clear();
        for (const auto &x : v.toArray()) if (const auto r = RepoConfig::fromJson(x.toObject())) m_repos.insert(r->path, *r);
        Q_EMIT configChanged();
    });
    load(method::CredentialsList, "credentials", {}, [this](const QJsonValue &v) {
        m_credentials.clear();
        for (const auto &x : v.toArray()) if (const auto c = CredentialBinding::fromJson(x.toObject())) m_credentials.insert(c->name, *c);
        Q_EMIT configChanged();
    });
    refreshConnectors();
    refreshExtensions();
    refreshUpdate();
    load(method::SettingsGet, "settings", {}, [this](const QJsonValue &v) {
        m_settings = Settings::fromJson(v.toObject());
        Q_EMIT settingsChanged();
    });
    load(method::UsageSummary, "usage", {}, [this](const QJsonValue &v) {
        const auto total = TokenUsage::fromJson(v.toObject().value("total").toObject());
        QStringList unpriced;
        for (const auto &m : v.toObject().value("unpriced_models").toArray()) unpriced << m.toString();
        m_usage = {{"inputTokens", double(total.inputTokens)}, {"outputTokens", double(total.outputTokens)},
                   {"cacheReadTokens", double(total.cacheReadTokens)}, {"costUsd", total.estimatedCostUsd},
                   {"unpricedModels", unpriced}};
        Q_EMIT configChanged();
    });
}

void AppController::refreshConnectors()
{
    // Older Cores do not have connectors.*: answer method-not-found means "not supported", not an error.
    m_client.call(QLatin1String(method::ConnectorsList), {}, this, [this](const RpcResult &r) {
        if (!r.ok) {
            m_connectorsSupported = r.errorCode != error_code::MethodNotFound ? m_connectorsSupported : false;
            if (r.errorCode != error_code::MethodNotFound) setLoadError(QStringLiteral("connectors"), r.errorMessage);
            m_connectors.clear();
            Q_EMIT configChanged();
            return;
        }
        setLoadError(QStringLiteral("connectors"), {});
        m_connectorsSupported = true;
        m_connectors.clear();
        for (const auto &x : r.result.toArray())
            m_connectors << QVariantMap{{"name", x.toObject().value("name").toString()}, {"configured", x.toObject().value("configured").toBool()}};
        Q_EMIT configChanged();
    });
}

void AppController::refreshInbox(const QJSValue &callback)
{
    Q_UNUSED(callback)
    load(method::InboxList, "inbox", {{"include_dismissed", true}}, [this](const QJsonValue &v) {
        QList<SourceItem> list;
        for (const auto &x : v.toArray()) if (const auto s = SourceItem::fromJson(x.toObject())) list << *s;
        m_inbox.setAll(list);
        emitCounts();
    });
}

void AppController::emitCounts() { Q_EMIT countsChanged(); }

// ---- removing finished agents from the list ------------------------------------------------------------

bool AppController::canRemove(const QString &id) const
{
    if (!m_removeSupported) return false;
    const auto s = m_agents.find(id);
    return s && (s->state == SessionState::Done || s->state == SessionState::Failed);
}

QStringList AppController::finishedAgentIds() const
{
    QStringList ids;
    for (int row = 0; row < m_agentsFiltered.rowCount(); ++row) {
        const auto agent = m_agentsFiltered.get(row);
        if (agent.value("state").toString() == QLatin1String("done")) ids << agent.value("agentId").toString();
    }
    return ids;
}

QVariantMap AppController::removalPrompt(const QStringList &ids) const
{
    QStringList folders;
    QString name;
    for (const auto &id : ids) {
        const auto s = m_agents.find(id);
        if (!s) continue;
        name = s->name;
        const bool remote = !s->host.isEmpty() && s->host != QLatin1String("local");
        if (s->path.isEmpty()) continue;
        if (remote || m_opener->folderExists(s->path)) folders << (remote ? QStringLiteral("on %1 at %2").arg(s->host, s->path) : s->path);
    }
    if (ids.size() == 1)
        return {{"title", QStringLiteral("Remove \"%1\" from the list?").arg(name)},
                {"message", QStringLiteral("Its files are not deleted.") + (folders.isEmpty() ? QString() : QStringLiteral(" The folder stays %1.").arg(folders.first().startsWith(QLatin1String("on ")) ? folders.first() : QStringLiteral("at ") + folders.first()))},
                {"button", QStringLiteral("Remove from list")}};
    return {{"title", QStringLiteral("Remove %1 finished agents from the list?").arg(ids.size())},
            {"message", QStringLiteral("Their files are not deleted.") + (folders.isEmpty() ? QString() : QStringLiteral(" The %1 folders stay where they are.").arg(folders.size()))},
            {"button", QStringLiteral("Remove %1 agents").arg(ids.size())}};
}

void AppController::removeAgents(const QStringList &ids, const QJSValue &callback)
{
    QStringList wanted;
    for (const auto &id : ids) if (canRemove(id)) wanted << id;
    if (wanted.isEmpty()) return;
    for (const auto &id : wanted) m_removing.insert(id);
    QJSValue cb = callback;
    callRpc(method::SessionsRemove, {{"ids", QJsonArray::fromStringList(wanted)}}, [this, cb, wanted](const RpcResult &r) mutable {
        for (const auto &id : wanted) m_removing.remove(id);
        QString message;
        QVariantList removed;
        if (!r.ok) {
            if (r.errorCode == error_code::MethodNotFound) { m_removeSupported = false; Q_EMIT configChanged(); }
            message = r.errorMessage;
        } else {
            for (const auto &x : r.result.toObject().value("removed").toArray()) removed << x.toString();
            QStringList lines;
            for (const auto &k : r.result.toObject().value("kept").toArray()) {
                const QString id = k.toObject().value("id").toString();
                const auto s = m_agents.find(id);
                lines << QStringLiteral("\"%1\": %2").arg(s ? s->name : id, k.toObject().value("reason").toString());
            }
            message = lines.join(QLatin1Char('\n'));
            if (!lines.isEmpty()) Q_EMIT errorMessage(message);
        }
        if (cb.isCallable()) if (QJSEngine *engine = qjsEngine(this)) cb.call({r.ok, engine->toScriptValue(removed), message});
    });
}

void AppController::probeRemoveSupport()
{
    // An empty list is refused by a current Core (invalid params) and changes nothing; an older Core does not know the method.
    callRpc(method::SessionsRemove, {{"ids", QJsonArray()}}, [this](const RpcResult &r) {
        const bool supported = r.ok || r.errorCode != error_code::MethodNotFound;
        if (supported == m_removeSupported) return;
        m_removeSupported = supported;
        Q_EMIT configChanged();
    });
}

/// Forgets an agent Core no longer lists. When it was open, the next one below opens (else the one above, else the inbox).
void AppController::dropAgent(const QString &id)
{
    if (!m_agents.find(id)) return; // the event and the reply both come: the second one finds nothing to do
    if (m_selected == id) {
        QStringList shown;
        for (int row = 0; row < m_agentsFiltered.rowCount(); ++row) shown << m_agentsFiltered.get(row).value("agentId").toString();
        const int at = shown.indexOf(id);
        auto free = [&](const QString &x) { return x != id && !m_removing.contains(x); };
        QString next;
        for (int i = at + 1; i < shown.size() && next.isEmpty(); ++i) if (free(shown[i])) next = shown[i];
        for (int i = at - 1; i >= 0 && next.isEmpty(); --i) if (free(shown[i])) next = shown[i];
        selectAgent(next);
    }
    m_agents.remove(id);
    if (m_view) m_view->forgetAgent(id);
    emitCounts();
    Q_EMIT agentRemoved(id);
}

QVariantMap AppController::groupCounts() const
{
    QVariantMap counts;
    for (const auto &s : m_agents.all()) {
        const QString g = stateGroup(s.state);
        counts[g] = counts.value(g).toInt() + 1;
    }
    return counts;
}

// ---- events -------------------------------------------------------------------------------------------

void AppController::onEvent(const Event &event)
{
    switch (event.type) {
    case Event::Type::SessionChanged:
        m_agents.upsert(event.session);
        emitCounts();
        if (event.session.id == m_selected) Q_EMIT selectedAgentChanged();
        break;
    case Event::Type::SessionRemoved:
        dropAgent(event.id);
        break;
    case Event::Type::ApprovalRequested: {
        m_approvals.upsert(event.approval);
        emitCounts();
        if (event.approval.sessionId == m_selected) Q_EMIT selectedAgentChanged();
        const auto agent = m_agents.find(event.approval.sessionId);
        Q_EMIT notify(QStringLiteral("approval_needed"),
                      (agent ? agent->name : QStringLiteral("An agent")) + QStringLiteral(" needs approval"),
                      sy::approvalCapabilityLabel(event.approval) + QStringLiteral(": ") + event.approval.detail,
                      event.approval.sessionId, event.approval.id);
        break;
    }
    case Event::Type::ApprovalDecided:
        m_approvals.upsert(event.approval);
        emitCounts();
        if (event.approval.sessionId == m_selected) Q_EMIT selectedAgentChanged();
        break;
    case Event::Type::InboxChanged:
        refreshInbox();
        break;
    case Event::Type::ExtensionsChanged:
        refreshExtensions();
        break;
    case Event::Type::UpdateChanged:
        applyUpdate(event.update);
        break;
    case Event::Type::TerminalWanted:
        Q_EMIT terminalWanted(event.id);
        break;
    case Event::Type::HostChanged:
        m_hosts.upsert(event.host);
        Q_EMIT configChanged();
        break;
    case Event::Type::Notice:
        // An approval request already raised its own notification above; Core sends both.
        if (event.noticeKind == NoticeKind::ApprovalNeeded && !m_approvals.pendingFor(event.sessionId).isEmpty()) break;
        Q_EMIT notify(toWire(event.noticeKind), event.title, event.body, event.sessionId, QString());
        break;
    }
}

// ---- calls --------------------------------------------------------------------------------------------

bool AppController::adminUnlocked() const { return !m_adminToken.isEmpty() && m_adminExpiry > QDateTime::currentDateTimeUtc(); }

void AppController::withAdminToken(std::function<void(bool, const QString &)> done)
{
    if (adminUnlocked()) { done(true, {}); return; }
    m_unlockWaiters << std::move(done);
    if (m_unlocking) return;
    if (!m_authenticator) {
        auto waiters = std::exchange(m_unlockWaiters, {});
        for (auto &w : waiters) w(false, QStringLiteral("No unlock method available"));
        return;
    }
    m_unlocking = true;
    m_authenticator->authenticate([this](bool ok, const QString &error) {
        auto finish = [this](bool success, const QString &message) {
            m_unlocking = false;
            auto waiters = std::exchange(m_unlockWaiters, {});
            for (auto &w : waiters) w(success, message);
        };
        if (!ok) { finish(false, error.isEmpty() ? QStringLiteral("Unlock cancelled") : error); return; }
        m_client.call(QLatin1String(method::AdminUnlock), {}, this, [this, finish](const RpcResult &r) {
            if (!r.ok) { finish(false, r.errorMessage); return; }
            const auto o = r.result.toObject();
            m_adminToken = o.value("admin_token").toString();
            QDateTime expiry = parseTime(o.value("expires_at"));
            m_adminExpiry = expiry.isValid() ? expiry : QDateTime::currentDateTimeUtc().addSecs(300);
            m_adminTimer.start(int(qMax<qint64>(1000, QDateTime::currentDateTimeUtc().msecsTo(m_adminExpiry))));
            Q_EMIT adminChanged();
            finish(true, {});
        });
    });
}

void AppController::callRpc(const QString &method, QJsonObject params, std::function<void(const RpcResult &)> done)
{
    const bool needsAdmin = isAdminMethod(method) || (method == QLatin1String(method::ApprovalsDecide)
                                                      && params.value("decision").toString() == QLatin1String("always"));
    auto finish = [this, method, params, done](const RpcResult &r) {
        if (r.ok) applyResult(method, params, r.result);
        done(r);
    };
    if (!needsAdmin) {
        m_client.call(method, params, this, finish);
        return;
    }
    // Admin call: unlock, send with the token, and if Core says the token is stale (restart), unlock and retry once.
    auto attempt = std::make_shared<std::function<void(bool)>>();
    *attempt = [this, method, params, done, finish, attempt](bool retryAllowed) {
        withAdminToken([this, method, params, done, finish, attempt, retryAllowed](bool ok, const QString &error) {
            if (!ok) { done(localFailure(error)); return; }
            QJsonObject p = params;
            p.insert("admin_token", m_adminToken);
            m_client.call(method, p, this, [this, finish, attempt, retryAllowed, done](const RpcResult &r) {
                if (!r.ok && r.errorCode == error_code::AdminRequired && retryAllowed) {
                    m_adminToken.clear();
                    Q_EMIT adminChanged();
                    (*attempt)(false);
                    return;
                }
                finish(r);
            });
        });
    };
    (*attempt)(true);
}

void AppController::applyResult(const QString &method, const QJsonObject &params, const QJsonValue &result)
{
    auto upsertSession = [this](const QJsonObject &o) {
        if (const auto s = Session::fromJson(o)) { m_agents.upsert(*s); emitCounts(); if (s->id == m_selected) Q_EMIT selectedAgentChanged(); }
    };
    if (method == QLatin1String(method::SessionsCreate)) {
        upsertSession(result.toObject());
        selectAgent(result.toObject().value("id").toString());
        // A sourced agent changes the inbox row ("agent already working on this").
        if (!params.value("source_item_id").isNull() && params.contains("source_item_id")) refreshInbox();
    } else if (method == QLatin1String(method::SessionsApprovePlan) || method == QLatin1String(method::SessionsRequestPlanChanges)
               || method == QLatin1String(method::SessionsRetry) || method == QLatin1String(method::SessionsGraduate)
               || method == QLatin1String(method::SessionsSetOverrides) || method == QLatin1String(method::SessionsGet)) {
        upsertSession(result.toObject());
    } else if (method == QLatin1String(method::SessionsLinkSource)) {
        upsertSession(result.toObject());
        refreshInbox();
    } else if (method == QLatin1String(method::SessionsFinish)) {
        upsertSession(result.toObject().value("session").toObject());
    } else if (method == QLatin1String(method::SessionsDiscard)) {
        // Core keeps a discarded agent as done: it leaves the list only when it is removed.
        callRpc(method::SessionsGet, {{"id", params.value("id").toString()}}, [this](const RpcResult &r) {
            if (r.ok) if (const auto s = Session::fromJson(r.result.toObject())) { m_agents.upsert(*s); emitCounts(); if (s->id == m_selected) Q_EMIT selectedAgentChanged(); }
        });
    } else if (method == QLatin1String(method::SessionsRemove)) {
        for (const auto &id : result.toObject().value("removed").toArray()) dropAgent(id.toString());
        refreshInbox(); // an inbox item of a removed agent can be sent again
    } else if (method == QLatin1String(method::ApprovalsDecide)) {
        if (const auto a = Approval::fromJson(result.toObject())) { m_approvals.upsert(*a); emitCounts(); Q_EMIT selectedAgentChanged(); }
    } else if (method == QLatin1String(method::InboxMarkSeen) || method == QLatin1String(method::InboxDismiss)) {
        if (const auto i = SourceItem::fromJson(result.toObject())) { m_inbox.upsert(*i); emitCounts(); }
    } else if (method == QLatin1String(method::InboxRefresh)) {
        refreshInbox();
    } else if (method == QLatin1String(method::SettingsSave)) {
        m_settings = Settings::fromJson(result.toObject());
        Q_EMIT settingsChanged();
        if (m_programsState != QLatin1String("idle") && m_programsState != QLatin1String("unsupported")) refreshPrograms();
    } else if (method == QLatin1String(method::PoliciesSave) || method == QLatin1String(method::PoliciesDelete)) {
        load(method::PoliciesList, "policies", {}, [this](const QJsonValue &v) {
            m_policies.clear();
            for (const auto &x : v.toArray()) if (const auto p = PolicyProfile::fromJson(x.toObject())) m_policies.insert(p->name, *p);
            Q_EMIT configChanged();
        });
    } else if (method == QLatin1String(method::CredentialsSave) || method == QLatin1String(method::CredentialsDelete)) {
        load(method::CredentialsList, "credentials", {}, [this](const QJsonValue &v) {
            m_credentials.clear();
            for (const auto &x : v.toArray()) if (const auto c = CredentialBinding::fromJson(x.toObject())) m_credentials.insert(c->name, *c);
            Q_EMIT configChanged();
        });
    } else if (method == QLatin1String(method::HostsAdd) || method == QLatin1String(method::HostsRemove)) {
        load(method::HostsList, "hosts", {}, [this](const QJsonValue &v) {
            QList<Host> list;
            for (const auto &x : v.toArray()) if (const auto h = Host::fromJson(x.toObject())) list << *h;
            m_hosts.setAll(list);
            Q_EMIT configChanged();
        });
    } else if (method == QLatin1String(method::ConnectorsSetToken)) {
        refreshConnectors();
    } else if (method == QLatin1String(method::UpdatesStatus) || method == QLatin1String(method::UpdatesCheck)
               || method == QLatin1String(method::UpdatesInstall)) {
        if (method == QLatin1String(method::UpdatesInstall)) m_installRequested = true;
        applyUpdate(UpdateStatus::fromJson(result.toObject()));
    } else if (method == QLatin1String(method::ReposSave)) {
        if (const auto r = RepoConfig::fromJson(result.toObject())) { m_repos.insert(r->path, *r); Q_EMIT configChanged(); }
    }
}

QJsonObject AppController::objectFromVariant(const QVariantMap &map) { return QJsonObject::fromVariantMap(map); }

void AppController::call(const QString &method, const QVariantMap &params, const QJSValue &callback)
{
    QJSValue cb = callback;
    callRpc(method, objectFromVariant(params), [this, cb](const RpcResult &r) mutable {
        if (!cb.isCallable()) {
            if (!r.ok) Q_EMIT errorMessage(r.errorMessage);
            return;
        }
        QJSEngine *engine = qjsEngine(this);
        if (!engine) return;
        cb.call({r.ok, engine->toScriptValue(r.result.toVariant()), r.errorMessage});
    });
}

QString AppController::approvalWarning(const QString &approvalId) const
{
    const auto a = m_approvals.find(approvalId);
    return a ? a->warning : QString();
}

QVariantMap AppController::approvalFolder(const QString &approvalId) const
{
    const auto a = m_approvals.find(approvalId);
    return a ? approvalFolderMap(*a) : QVariantMap();
}

void AppController::decideApproval(const QString &approvalId, const QString &decision, const QString &note, const QJSValue &callback, bool openFolder)
{
    DecideApproval d;
    d.id = approvalId;
    d.decision = fromWire<ApprovalDecision>(decision).value_or(ApprovalDecision::Deny);
    d.answeredFrom = AnsweredFrom::App;
    d.note = note;
    const auto known = m_approvals.find(approvalId);
    d.openFolder = openFolder && d.decision == ApprovalDecision::Session && known && known->folder;
    call(method::ApprovalsDecide, d.toJson().toVariantMap(), callback);
}

void AppController::createAgent(const QVariantMap &r, const QJSValue &callback)
{
    CreateSessionRequest req;
    req.name = wireString(r, "name");
    req.workspace = fromWire<WorkspaceKind>(wireString(r, "workspace")).value_or(WorkspaceKind::Scratch);
    req.repoPath = wireString(r, "repoPath");
    req.branch = wireString(r, "branch");
    req.baseBranch = wireString(r, "baseBranch");
    req.folderPath = wireString(r, "folderPath");
    req.sourceItemId = wireString(r, "sourceItemId");
    req.agent = wireString(r, "agent");
    req.policy = wireString(r, "policy");
    req.host = wireString(r, "host");
    req.firstPrompt = wireString(r, "firstPrompt");
    req.extraFolders = r.value("extraFolders").toStringList();
    if (r.contains("planFirst")) req.planFirst = r.value("planFirst").toBool();
    if (r.contains("remoteControl")) req.remoteControl = r.value("remoteControl").toBool();
    call(method::SessionsCreate, req.toJson().toVariantMap(), callback);
}

void AppController::unlockAdmin(const QJSValue &callback)
{
    QJSValue cb = callback;
    withAdminToken([this, cb](bool ok, const QString &error) mutable {
        if (!cb.isCallable()) { if (!ok) Q_EMIT errorMessage(error); return; }
        cb.call({ok, QJSValue(), error});
    });
}

// ---- selection and derived state ----------------------------------------------------------------------

void AppController::registerTerminalHost()
{
    if (!directTerminal()) return;
    // An app that is being replaced hosts nothing new: Core would offer it an agent that starts just before the restart.
    if (m_installRequested || m_relaunching || !m_updatedTo.isEmpty()) return;
    // Registering again only updates what is on screen; Core starts the one on screen first.
    QJsonObject params{{"client_id", m_clientId}};
    if (!m_selected.isEmpty()) params.insert("on_screen", m_selected);
    m_client.call(QLatin1String(method::TerminalsRegister), params, this, [](const RpcResult &) {});
}

void AppController::selectAgent(const QString &id)
{
    if (m_selected == id) return;
    m_selected = id;
    if (m_client.state() == CoreClient::State::Connected) registerTerminalHost();
    if (m_view) m_view->setSelectedAgent(id);
    m_approvalsFiltered.setFilters({{"sessionId", id.isEmpty() ? QStringLiteral("\x01none") : id}});
    Q_EMIT selectedAgentChanged();
}

void AppController::openAgent(const QString &id, const QString &tab)
{
    setTab(id, tab);
    selectAgent(id);
    m_requestedTab = tab;
    Q_EMIT tabRequested();
}

void AppController::showInbox() { selectAgent(QString()); }

QVariantList AppController::approvalAlso(const Approval &approval)
{
    QVariantList out;
    for (const auto &p : approval.also) {
        const auto cap = fromWire<Capability>(p.capability);
        out << QVariantMap{{"capability", p.capability}, {"capabilityLabel", cap ? sy::capabilityLabel(*cap) : sy::humanizedCapability(p.capability)}, {"detail", p.detail}};
    }
    return out;
}

QVariantMap AppController::agentMap(const Session &s) const
{
    QVariantMap m;
    m["id"] = s.id;
    m["name"] = s.name;
    m["agent"] = toWire(s.agent);
    m["host"] = s.host;
    // Why something is off for this agent; empty for one on this computer.
    m["notYetReason"] = isLocalHost(s.host) ? QString() : QStringLiteral("Not available for agents on %1 yet").arg(s.host);
    m["workspaceKind"] = toWire(s.workspaceKind);
    m["isScratch"] = s.workspaceKind == WorkspaceKind::Scratch;
    m["path"] = s.path;
    m["extraFolders"] = s.extraFolders;
    m["otherAgentsNote"] = sy::otherAgentsLine(s.otherAgents, true);
    m["repoPath"] = s.repoPath;
    m["branch"] = s.branch;
    m["baseBranch"] = s.baseBranch;
    m["graduatedTo"] = s.graduatedTo;
    m["knownGaps"] = s.knownGaps;
    m["outsidePolicy"] = s.outsidePolicy;
    m["usesLfs"] = s.usesLfs;
    m["failureReason"] = s.failureReason;
    m["needsProjectConsent"] = s.needsProjectConsent;
    m["unreviewableFiles"] = s.unreviewableFiles;
    m["planFirst"] = s.planFirst;
    m["planApproved"] = s.planApproved;
    m["policy"] = s.policy;
    m["overrides"] = overridesToJson(s.overrides).toVariantMap();
    m["state"] = toWire(s.state);
    m["stateLabel"] = stateLabel(s.state);
    m["group"] = stateGroup(s.state);
    m["waitingReason"] = s.waitingReason ? toWire(*s.waitingReason) : QString();
    m["terminal"] = toWire(s.terminal);
    m["interruptedWhileWorking"] = s.interruption && s.interruption->wasWorking;
    m["lastMessage"] = s.lastMessage;
    m["unusedForDays"] = unusedForDays(s, QDateTime::currentDateTimeUtc());
    m["prUrl"] = s.prUrl;
    m["prLinkAllowed"] = !linkToOpen(s.prUrl, jiraBase()).isEmpty();
    const auto folder = folderActionFor(s);
    m["folderLabel"] = folder.label;
    m["folderEnabled"] = folder.enabled;
    m["folderReason"] = folder.reason;
    m["createdAt"] = s.createdAt;
    m["endedAt"] = s.endedAt;
    m["usage"] = QVariantMap{{"inputTokens", double(s.usage.inputTokens)}, {"outputTokens", double(s.usage.outputTokens)},
                             {"cacheReadTokens", double(s.usage.cacheReadTokens)}, {"cacheWriteTokens", double(s.usage.cacheWriteTokens)},
                             {"costUsd", s.usage.estimatedCostUsd}};
    m["sourceItemId"] = s.sourceItemId;
    if (const auto item = m_inbox.find(s.sourceItemId)) {
        m["sourceTitle"] = item->title;
        m["sourceUrl"] = item->url;
        m["sourceKind"] = toWire(item->source);
        m["sourceLinkLabel"] = linkLabel(toWire(item->source), item->url);
        m["sourceExternalId"] = item->externalId;
    } else {
        m["sourceTitle"] = QString();
        m["sourceUrl"] = QString();
        m["sourceKind"] = QString();
        m["sourceLinkLabel"] = QString();
        m["sourceExternalId"] = QString();
    }
    const auto pending = m_approvals.pendingFor(s.id);
    m["pendingApprovalCount"] = int(pending.size());
    if (!pending.isEmpty()) {
        m["firstApprovalId"] = pending.first().id;
        m["firstApprovalLabel"] = sy::approvalCapabilityLabel(pending.first());
        m["firstApprovalDetail"] = pending.first().detail;
        m["firstApprovalAlso"] = approvalAlso(pending.first());
        m["firstApprovalWarning"] = pending.first().warning;
        m["firstApprovalFolder"] = approvalFolderMap(pending.first());
    } else {
        m["firstApprovalFolder"] = QVariantMap();
        m["firstApprovalWarning"] = QString();
        m["firstApprovalAlso"] = QVariantList();
        m["firstApprovalId"] = QString();
        m["firstApprovalLabel"] = QString();
        m["firstApprovalDetail"] = QString();
    }
    return m;
}

QVariantMap AppController::selectedAgent() const
{
    const auto s = m_agents.find(m_selected);
    return s ? agentMap(*s) : QVariantMap();
}

QVariantList AppController::policies() const
{
    QVariantList out;
    for (const auto &p : m_policies) out << p.toJson().toVariantMap();
    return out;
}
QVariantList AppController::repos() const
{
    QVariantList out;
    for (const auto &r : m_repos) out << r.toJson().toVariantMap();
    return out;
}
QVariantList AppController::credentials() const
{
    QVariantList out;
    for (const auto &c : m_credentials) out << c.toJson().toVariantMap();
    return out;
}
QString AppController::thisComputerNote() const
{
    return hostNames().size() > 1 ? QStringLiteral("For this computer only. Agents on other computers do not use it.") : QString();
}
QString AppController::notMeasuredNote() const
{
    for (const auto &s : m_agents.all())
        if (!isLocalHost(s.host) && s.state != SessionState::Done && s.state != SessionState::Failed && s.waitingReason != WaitingReason::Interrupted)
            return QStringLiteral("Agents on other computers are not measured yet");
    return {};
}
QStringList AppController::hostNames() const
{
    // "local" first: it is the default host for new agents.
    QStringList out{QStringLiteral("local")};
    for (const auto &h : m_hosts.all()) if (h.name != QLatin1String("local")) out << h.name;
    return out;
}

QVariantList AppController::capabilities() const
{
    QVariantList out;
    for (const auto &wire : allWireValues<Capability>())
        out << QVariantMap{{"id", wire}, {"label", sy::capabilityLabel(*fromWire<Capability>(wire))}};
    return out;
}
QString AppController::capabilityLabel(const QString &wire) const
{
    const auto c = fromWire<Capability>(wire);
    return c ? sy::capabilityLabel(*c) : humanizedCapability(wire);
}

QVariantMap AppController::inboxItem(const QString &id) const
{
    const auto i = m_inbox.find(id);
    if (!i) return {};
    return {{"id", i->id}, {"source", toWire(i->source)}, {"externalId", i->externalId}, {"url", i->url}, {"title", i->title},
            {"body", i->body}, {"status", i->status}, {"seen", i->seen}, {"dismissed", i->dismissed}, {"sessionId", i->sessionId},
            {"changes", i->changes}, {"updatedAt", i->updatedAt}};
}

void AppController::setInboxFilter(const QString &source, bool unseenOnly, bool showDismissed)
{
    QVariantMap f;
    if (!showDismissed) f.insert("dismissed", false);
    if (!source.isEmpty()) f.insert("source", source);
    if (unseenOnly) f.insert("seen", false);
    m_inboxFiltered.setFilters(f);
    m_inboxFilterState = {{"source", source}, {"unseenOnly", unseenOnly}, {"showDismissed", showDismissed}};
    if (m_view) m_view->setInboxFilter(source, unseenOnly, showDismissed);
}

void AppController::setAgentSearch(const QString &text)
{
    m_agentsFiltered.setSearchText(text);
    m_agentSearch = text;
    if (m_view) m_view->setAgentSearch(text);
}

// ---- saved view ---------------------------------------------------------------------------------------

void AppController::setViewState(ViewState *state)
{
    m_view = state;
    if (!m_view) return;
    m_section = m_view->section();
    m_settingsSection = m_view->settingsSection();
    m_sidebarWidth = m_view->sidebarWidth();
    setTheme(m_view->theme());
    m_skillFilters = m_view->skillFilters();
    const auto f = m_view->inboxFilter();
    setInboxFilter(f.value("source").toString(), f.value("unseenOnly").toBool(), f.value("showDismissed").toBool());
    setAgentSearch(m_view->agentSearch());
    Q_EMIT viewChanged();
}

void AppController::restoreView()
{
    if (m_restored) return;
    m_restored = true;
    if (!m_view) return;
    const QString saved = m_view->selectedAgent();
    if (saved.isEmpty()) return; // a page was open: section was restored in setViewState
    if (m_agents.find(saved)) { selectAgent(saved); return; }
    // The agent is gone (finished and cleaned up, or removed). Land on the first agent waiting on the owner.
    for (const auto &s : m_agents.all()) {
        if (s.state == SessionState::WaitingOnMe) { selectAgent(s.id); return; }
    }
    m_view->setSelectedAgent({});
    setSection(QStringLiteral("inbox"));
}

void AppController::setThemeApplier(ThemeApplier *applier)
{
    m_themeApplier = applier;
    if (applier) setTheme(m_theme);
}

void AppController::setTheme(const QString &theme)
{
    const QString t = theme == QLatin1String("light") || theme == QLatin1String("dark") ? theme : QStringLiteral("system");
    const QString problem = m_themeApplier ? m_themeApplier->apply(t) : QString();
    if (t == m_theme && problem == m_themeError && m_themeApplier == nullptr) return;
    m_theme = t;
    m_themeError = problem;
    if (m_view && problem.isEmpty()) m_view->setTheme(t);
    Q_EMIT themeChanged();
}

void AppController::setSection(const QString &section)
{
    if (m_section == section) return;
    m_section = section;
    if (m_view) m_view->setSection(section);
    Q_EMIT viewChanged();
}
void AppController::setSettingsSection(const QString &section)
{
    if (m_settingsSection == section) return;
    m_settingsSection = section;
    if (m_view) m_view->setSettingsSection(section);
    Q_EMIT viewChanged();
}
void AppController::setSidebarWidth(int width)
{
    if (m_sidebarWidth == width) return;
    m_sidebarWidth = width;
    if (m_view) m_view->setSidebarWidth(width);
    Q_EMIT viewChanged();
}
void AppController::setSkillFilters(const QVariantMap &filters)
{
    if (m_skillFilters == filters) return;
    m_skillFilters = filters;
    if (m_view) m_view->setSkillFilters(filters);
    Q_EMIT viewChanged();
}
QString AppController::tabFor(const QString &agentId) const { return m_view ? m_view->tabFor(agentId) : m_tabs.value(agentId, QStringLiteral("terminal")); }
void AppController::setTab(const QString &agentId, const QString &tab)
{
    if (agentId.isEmpty()) return;
    m_tabs.insert(agentId, tab);
    if (m_view) m_view->setTab(agentId, tab);
}

QString AppController::linkLabel(const QString &sourceKind, const QString &url) const
{
    const auto kind = fromWire<SourceKind>(sourceKind);
    if (!kind || linkToOpen(url, jiraBase()).isEmpty()) return {};
    return sourceLinkLabel(*kind);
}

bool AppController::openWebLink(const QString &url)
{
    const QString allowed = linkToOpen(url, jiraBase());
    return !allowed.isEmpty() && m_opener->openUrl(QUrl(allowed));
}

FolderAction AppController::folderActionFor(const Session &s) const
{
    // A remote agent's folder is on its host: a local folder of the same name would be a different place.
    const bool remote = !s.host.isEmpty() && s.host != QLatin1String("local");
    return folderAction(s.host, s.path, !remote && m_opener->folderExists(s.path), !m_opener->vsCode().isEmpty());
}

bool AppController::openFolder(const QString &agentId)
{
    const auto s = m_agents.find(agentId);
    if (!s || !folderActionFor(*s).enabled) return false;
    if (const QString code = m_opener->vsCode(); !code.isEmpty()) return m_opener->start(code, {s->path});
    return m_opener->openUrl(QUrl::fromLocalFile(s->path));
}

bool AppController::openLink(const QString &url) const
{
    if (!sy::isSafeLink(url)) return false;
    return QDesktopServices::openUrl(QUrl(url));
}
QString AppController::safeMarkdown(const QString &markdown) const { return sy::sanitizeMarkdown(markdown); }

void AppController::refreshExtensions()
{
    // Older Cores have no extensions.*: method-not-found means "not supported", not an error.
    auto fail = [this](const RpcResult &r) {
        const bool unsupported = r.errorCode == error_code::MethodNotFound;
        m_extensionsSupported = !unsupported && m_extensionsSupported;
        if (!unsupported) setLoadError(QStringLiteral("extensions"), r.errorMessage);
        m_extensions.clear();
        m_marketplaces.clear();
        m_extensionsLoaded = true;
        Q_EMIT extensionsChanged();
    };
    m_client.call(QLatin1String(method::ExtensionsList), {}, this, [this, fail](const RpcResult &r) {
        if (!r.ok) { fail(r); return; }
        setLoadError(QStringLiteral("extensions"), {});
        m_extensionsSupported = true;
        m_extensions.clear();
        for (const auto &x : r.result.toArray()) m_extensions << x.toObject().toVariantMap();
        m_extensionsLoaded = true;
        Q_EMIT extensionsChanged();
        refreshExtensionWarnings(); // asked after the list: it reports on the most recent one
    });
    m_client.call(QLatin1String(method::MarketplacesList), {}, this, [this](const RpcResult &r) {
        if (!r.ok) return;
        m_marketplaces.clear();
        for (const auto &x : r.result.toArray()) m_marketplaces << x.toObject().toVariantMap();
        Q_EMIT extensionsChanged();
    });
}

void AppController::refreshExtensionWarnings()
{
    // An older Core has no such method: no warnings then.
    m_client.call(QLatin1String(method::ExtensionsWarnings), {}, this, [this](const RpcResult &r) {
        QStringList warnings;
        if (r.ok) for (const auto &w : r.result.toArray()) if (!w.toString().isEmpty()) warnings << w.toString();
        if (warnings == m_extensionWarnings) return;
        m_extensionWarnings = warnings;
        Q_EMIT extensionsChanged();
    });
}

QString AppController::formatTime(const QVariant &time) const
{
    const QDateTime t = time.toDateTime();
    if (!t.isValid()) return {};
    const qint64 secs = t.secsTo(QDateTime::currentDateTimeUtc());
    if (secs < 60) return QStringLiteral("just now");
    if (secs < 3600) return QStringLiteral("%1 min ago").arg(secs / 60);
    if (secs < 86400) return QStringLiteral("%1 h ago").arg(secs / 3600);
    return t.toLocalTime().toString(QStringLiteral("d MMM yyyy"));
}

QString AppController::formatTokens(double count) const
{
    if (count >= 1e6) return QString::number(count / 1e6, 'f', 1) + QLatin1String("M");
    if (count >= 1e3) return QString::number(count / 1e3, 'f', 1) + QLatin1String("k");
    return QString::number(qint64(count));
}

// ---- starting Core ------------------------------------------------------------------------------------

void AppController::startCore()
{
    if (m_coreStarting) return;
    m_coreStarting = true;
    m_coreStartError.clear();
    Q_EMIT coreStartChanged();
    m_coreProcess = std::make_unique<QProcess>();
    m_coreProcess->setProcessChannelMode(QProcess::MergedChannels);
    auto *proc = m_coreProcess.get();
    auto finish = [this, proc](const QString &error) {
        m_coreStarting = false;
        m_coreStartError = error;
        Q_EMIT coreStartChanged();
        proc->deleteLater();
        m_coreProcess.release();
    };
    connect(proc, &QProcess::errorOccurred, this, [this, proc, finish](QProcess::ProcessError e) {
        if (e == QProcess::FailedToStart) finish(QStringLiteral("Could not run %1: %2").arg(proc->program(), proc->errorString()));
    });
    connect(proc, &QProcess::finished, this, [this, proc, finish](int code, QProcess::ExitStatus status) {
        if (status == QProcess::NormalExit && code == 0) {
            finish({});
            m_client.stop();
            m_client.start(); // do not wait for the next backoff tick
            return;
        }
        const QString output = QString::fromLocal8Bit(proc->readAll()).trimmed();
        finish(output.isEmpty() ? QStringLiteral("Starting Switchyard Core failed (exit code %1)").arg(code) : output);
    });
    proc->start(m_coreStartCommand.first(), m_coreStartCommand.mid(1));
}

// ---- updates ------------------------------------------------------------------------------------------

QString AppController::installedExecutablePath(const QString &path)
{
    static const QString deleted = QStringLiteral(" (deleted)");
    return path.endsWith(deleted) ? path.chopped(deleted.size()) : path;
}

void AppController::setAppVersion(const QString &version)
{
    m_appVersion = version;
    evaluateVersions();
    Q_EMIT updateChanged();
}

void AppController::refreshPrograms()
{
    // The first lookup can take seconds (Core asks the owner's shell), so the pane shows "loading" meanwhile.
    m_programsState = QStringLiteral("loading");
    Q_EMIT programsChanged();
    m_client.call(QLatin1String(method::AgentsPrograms), {}, this, [this](const RpcResult &r) {
        if (!r.ok) {
            // An older Core has no agents.programs: the pane hides its status line and shows no error.
            m_programsState = r.errorCode == error_code::MethodNotFound ? QStringLiteral("unsupported") : QStringLiteral("error");
            m_programs.clear();
        } else {
            m_programs.clear();
            for (const auto &x : r.result.toArray()) m_programs << x.toObject().toVariantMap();
            m_programsState = QStringLiteral("ready");
        }
        Q_EMIT programsChanged();
    });
}

void AppController::refreshUpdate()
{
    m_client.call(QLatin1String(method::UpdatesStatus), {}, this, [this](const RpcResult &r) {
        if (!r.ok) {
            // An older Core has no updates.*: show nothing, and no error.
            if (r.errorCode == error_code::MethodNotFound) {
                m_updateSupported = false;
                Q_EMIT updateChanged();
            } else {
                setLoadError(QStringLiteral("updates"), r.errorMessage);
            }
            return;
        }
        setLoadError(QStringLiteral("updates"), {});
        applyUpdate(UpdateStatus::fromJson(r.result.toObject()));
    });
}

void AppController::applyUpdate(const UpdateStatus &status)
{
    m_update = status;
    m_updateSupported = true;
    m_updateLocalError.clear();
    if (status.phase == UpdatePhase::Installing) {
        m_sawInstalling = true;
        m_installingWhileConnected = m_client.state() == CoreClient::State::Connected;
    } else {
        m_installingWhileConnected = false;
    }
    // A failed install ends the request; "Try Again" makes a new one. This app stays, so it hosts terminals again.
    if (m_installRequested && status.phase == UpdatePhase::Idle && !status.error.isEmpty()) {
        m_installRequested = false;
        if (m_client.state() == CoreClient::State::Connected) registerTerminalHost();
    }
    evaluateVersions();
    Q_EMIT updateChanged();
}

namespace {
QVersionNumber versionOf(QString text)
{
    if (text.startsWith(QLatin1Char('v'))) text.remove(0, 1);
    return QVersionNumber::fromString(text);
}
} // namespace

void AppController::evaluateVersions()
{
    const QVersionNumber core = versionOf(m_update.currentVersion), app = versionOf(m_appVersion);
    const bool coreNewer = m_updateSupported && !core.isNull() && !app.isNull() && core > app;
    const bool afterInstall = std::exchange(m_reconnectedAfterInstall, false);
    if (!coreNewer) {
        m_updatedTo.clear();
        // Core came back as the same version: the installer did not run to the end.
        if (afterInstall && m_installRequested && m_update.phase == UpdatePhase::Idle) {
            m_installRequested = false;
            m_sawInstalling = false;
            if (m_update.error.isEmpty()) m_updateLocalError = QStringLiteral("The update was not installed.");
            registerTerminalHost();
        }
        return;
    }
    const QString version = m_update.currentVersion;
    if (m_installRequested && !m_relaunching && relaunchedFor() != version) {
        m_updatedTo.clear();
        requestRelaunch(version); // the owner pressed Update Now: finish the job by starting the new app
        return;
    }
    if (!m_relaunching) m_updatedTo = version;
}

void AppController::requestRelaunch(const QString &version)
{
    m_relaunching = true;
    if (m_view) m_view->setRelaunchedFor(version);
    m_relaunchedForMemory = version;
    Q_EMIT relaunchRequested(version);
}

QString AppController::relaunchedFor() const { return m_view ? m_view->relaunchedFor() : m_relaunchedForMemory; }

void AppController::relaunchFailed()
{
    m_relaunching = false;
    m_installRequested = false;
    if (m_client.state() == CoreClient::State::Connected) registerTerminalHost();
    evaluateVersions();
    Q_EMIT updateChanged();
}

void AppController::requestLeave(std::function<void()> proceed, std::function<void()> cancelled)
{
    if (!m_toolFiles.dirty()) { proceed(); return; }
    if (m_leaveProceed) { if (cancelled) cancelled(); return; } // already asking
    m_leaveProceed = std::move(proceed);
    m_leaveCancelled = std::move(cancelled);
    Q_EMIT leaveAsked();
}

QString AppController::plainText(const QString &text)
{
    // Qt::mightBeRichText looks for a "<tag" or "&lt;" in the first line; a zero-width space after "<" and "&" breaks both.
    QString out;
    out.reserve(text.size());
    for (int i = 0; i < text.size(); ++i) {
        out += text[i];
        if ((text[i] == QLatin1Char('<') || text[i] == QLatin1Char('&')) && (i + 1 >= text.size() || text[i + 1] != QChar(0x200B))) out += QChar(0x200B);
    }
    return out;
}

QStringList AppController::workingAgentNames() const
{
    QStringList names;
    for (const auto &a : m_agents.all())
        if (a.state == SessionState::Running || a.state == SessionState::Planning || a.state == SessionState::Preparing) names << (a.name.isEmpty() ? a.id : a.name);
    return names;
}

void AppController::askBeforeStopping(const QString &reason, std::function<void()> proceed, std::function<void()> cancelled)
{
    const auto names = workingAgentNames();
    if (names.isEmpty()) { proceed(); return; }
    if (m_quitProceed) { if (cancelled) cancelled(); return; } // already asking
    m_quitProceed = std::move(proceed);
    m_quitCancelled = std::move(cancelled);
    m_quitReason = reason;
    Q_EMIT quitAsked(names, reason);
}

void AppController::stopAllRuns(const QString &reason, std::function<void()> then, int limitMs)
{
    // Core answers when every run ended or after 10 s; the app does not wait longer than that either way.
    auto done = std::make_shared<std::function<void()>>(std::move(then));
    auto finish = [done] { if (auto f = std::exchange(*done, nullptr)) f(); };
    QTimer::singleShot(limitMs >= 0 ? limitMs : m_quitWaitMs, this, finish);
    m_client.call(QLatin1String(method::RunsStopAll), {{"reason", reason}}, this, [finish](const RpcResult &) { finish(); });
}

void AppController::askQuit(std::function<void()> proceed, std::function<void()> cancelled)
{
    if (!directTerminal()) { proceed(); return; }
    askBeforeStopping(QStringLiteral("app_quit"), [this, proceed = std::move(proceed)]() mutable { stopAllRuns(QStringLiteral("app_quit"), std::move(proceed)); }, std::move(cancelled));
}

void AppController::confirmQuit()
{
    auto proceed = std::exchange(m_quitProceed, nullptr);
    m_quitCancelled = nullptr;
    if (proceed) proceed();
}

void AppController::cancelQuit()
{
    auto cancelled = std::exchange(m_quitCancelled, nullptr);
    m_quitProceed = nullptr;
    if (cancelled) cancelled();
}

void AppController::continueAgent(const QString &id, const QJSValue &callback)
{
    call(method::SessionsContinue, {{"id", id}}, callback);
}

void AppController::confirmLeave()
{
    auto proceed = std::exchange(m_leaveProceed, nullptr);
    m_leaveCancelled = nullptr;
    if (proceed) proceed();
}

void AppController::cancelLeave()
{
    auto cancelled = std::exchange(m_leaveCancelled, nullptr);
    m_leaveProceed = nullptr;
    if (cancelled) cancelled();
}

void AppController::restartSwitchyard()
{
    if (m_updatedTo.isEmpty() || m_relaunching) return;
    requestRelaunch(m_updatedTo);
    Q_EMIT updateChanged();
}

void AppController::setRestarting(bool on)
{
    if (!on) m_restartingTimer.stop();
    else m_restartingTimer.start(m_restartingGraceMs);
    if (m_restarting == on) return;
    m_restarting = on;
    Q_EMIT updateChanged();
}

bool AppController::updateBannerVisible() const
{
    if (!m_updateSupported || !m_update.available || m_client.state() != CoreClient::State::Connected) return false;
    const bool working = m_installRequested || m_update.phase == UpdatePhase::Downloading || m_update.phase == UpdatePhase::Installing;
    return working || m_dismissedVersion != m_update.available->version;
}

void AppController::dismissUpdate()
{
    if (!m_update.available) return;
    m_dismissedVersion = m_update.available->version;
    Q_EMIT updateChanged();
}

QVariantMap AppController::updateInfo() const
{
    const bool has = m_updateSupported && m_update.available.has_value();
    const bool idle = m_update.phase == UpdatePhase::Idle || m_update.phase == UpdatePhase::Checking;
    const QString url = has ? m_update.available->url : QString();
    // Release notes and links come from a web page: only an https page is offered as a link.
    const bool https = QUrl(url).scheme().toLower() == QLatin1String("https");
    QVariantMap m{
        {"supported", m_updateSupported}, {"available", has}, {"currentVersion", m_update.currentVersion},
        {"phase", toWire(m_update.phase)}, {"progress", m_update.progress},
        {"error", m_updateLocalError.isEmpty() ? m_update.error : m_updateLocalError},
        {"blocker", m_update.blocker}, {"lastChecked", formatTime(m_update.lastChecked)},
        {"busy", m_update.phase == UpdatePhase::Downloading || m_update.phase == UpdatePhase::Installing},
        {"checking", m_update.phase == UpdatePhase::Checking},
        {"canInstall", has && idle && m_update.blocker.isEmpty()},
        {"version", has ? m_update.available->version : QString()},
        {"notes", has ? m_update.available->notes : QString()},
        {"releaseUrl", https ? url : QString()},
        {"sizeText", has && m_update.available->size > 0 ? QLocale().formattedDataSize(qint64(m_update.available->size)) : QString()}};
    return m;
}

void AppController::installUpdate()
{
    if (!updateInfo().value("canInstall").toBool()) return;
    // With the direct terminal an update stops the agents (Core refuses to install while runs are live unless told to):
    // the owner is asked first when any of them is working.
    if (!directTerminal()) { install(false); return; }
    askBeforeStopping(QStringLiteral("update"), [this] { install(true); }, {});
}

void AppController::install(bool stopAgents)
{
    if (!m_update.available) return;
    const QString version = m_update.available->version;
    m_updateLocalError.clear();
    QJsonObject params{{"version", version}};
    if (stopAgents) params.insert("stop_agents", true);
    callRpc(method::UpdatesInstall, params, [this, stopAgents](const RpcResult &r) {
        if (r.ok) return;
        // Not on offer any more, or already running: show what Core has now instead of a stale offer.
        m_installRequested = false;
        m_updateLocalError = r.errorMessage;
        Q_EMIT updateChanged();
        // Core's own message stays on screen when it refused even though the owner agreed to stop the agents.
        if (r.errorCode == error_code::Conflict && !stopAgents) refreshUpdate();
    });
}

void AppController::checkForUpdates()
{
    callRpc(method::UpdatesCheck, {}, [this](const RpcResult &r) {
        if (r.ok) return;
        m_updateLocalError = r.errorMessage;
        Q_EMIT updateChanged();
    });
}
