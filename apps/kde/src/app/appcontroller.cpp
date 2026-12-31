#include "appcontroller.h"
#include "models/agentkinds.h"
#include <QStandardPaths>
#include <QDir>

#include <utility>

#include <QCoreApplication>
#include <QClipboard>
#include <QDesktopServices>
#include <QGuiApplication>
#include <QLocale>
#include <QVersionNumber>
#include <QUrl>

#include "client/markdown.h"
#include "models/jump.h"

#include <QJSEngine>
#include <QJsonDocument>
#include <QQuickTextDocument>
#include <QTextDocument>
#include <QTextOption>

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
      m_connectorCards([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
                       [this] { return m_client.socketPath(); }),
      m_boards([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }),
      m_hold([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }),
      m_calendar([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
                 [this] { return m_client.socketPath(); }, &m_hold),
      m_workers([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }),
      m_questions([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
                  [this](const QString &id) { return m_agents.find(id); }),
      m_questionsPage(m_questions, [this] { return m_agents.all(); }, [this](const Session &s) { return aboutAgent(s); }),
      m_toolFiles([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }),
      m_suggest([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }),
      m_reader([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, &m_inbox),
      m_itemActions([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, &m_reader),
      m_ticketCheck([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, &m_reader),
      m_templates([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }),
      // Several agents started together open none of them: the sheet shows each result.
      m_startPlan([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) {
                      m_client.call(m, p, this, [this, m, p, done](const RpcResult &r) {
                          if (r.ok) applyResult(m, p, r.result, false);
                          done(r);
                      });
                  },
                  {[this](const QString &id) { return m_inbox.find(id); }, [this](const QString &id) { return m_agents.find(id); },
                   [this](const QString &item) {
                       QStringList ids;
                       for (const Session &s : m_agents.all())
                           if (s.sourceItemId == item) ids << s.id;
                       return ids;
                   },
                   [this] { return m_repos.values(); }, [this] { return m_settings; }},
                  &m_templates),
      m_progress([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
                 {[this](const QString &id) { return m_agents.find(id); },
                  [this] {
                      bool running = false;
                      for (const Session &s : m_agents.all()) {
                          if (s.state != SessionState::Running && s.state != SessionState::WaitingOnMe) continue;
                          if (s.progress && s.progress->hasList) return false;
                          running = true;
                      }
                      return running;
                  },
                  [this] { return !m_settings.received.value("step_lists").toBool(true); }}),
      m_copies([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
               [this](const QString &id) { return m_agents.find(id); }),
      m_teach([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }),
      m_attachments([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
                    [this](const QString &id) { return sy::hasDialog(session(id)); }),
      m_circles([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
                [this](const QString &id) { return m_agents.find(id); }),
      m_tell([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, &m_questions),
      m_collisions([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
                   [this](const QString &id) { return m_agents.find(id); }),
      m_limits([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
               {[this](const QString &id) { return m_agents.find(id); }, [this] { return m_settings.received; },
                [this](const QJsonObject &settings) { applySettings(settings); }, [this] { return m_clientId; }},
               &m_questions),
      m_engineSwitch([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }),
      m_plan([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
             [this](const QString &id) { return m_agents.find(id); }, &m_questions),
      m_timeline([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
                 [this](const QString &id) { return m_agents.find(id); }),
      m_tunnels([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, &m_questions),
      m_logReader([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, &m_questions),
      m_pulls([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
              [this](const QString &id) { return m_agents.find(id); }, &m_questions),
      m_search([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }),
      m_branches([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, [this](const QString &id) { return m_agents.find(id); }),
      m_running([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, [this](const QString &id) { return m_agents.find(id); }),
      m_files([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, [this](const QString &id) { return m_agents.find(id); }),
      m_toolbox([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, [this](const QString &id) { return m_agents.find(id); }),
      m_account([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, [this](const QString &id) { return m_agents.find(id); }),
      m_bundles([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, [this](const QString &id) { return m_agents.find(id); }, [this](const QString &id) { return sy::hasDialog(session(id)); }),
      m_servers([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, [this](const QString &id) { return m_agents.find(id); }),
      m_connections([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, [this](const QString &id) { return m_agents.find(id); }, nullptr, true),
      m_routines([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); },
                 {&m_connections,
                  [](const QString &wire) { const auto kind = sy::agent_kinds::all(); for (const auto &k : kind) if (k.wire == wire) return k.name; return wire; },
                  [this](const QString &id) { return m_agents.find(id).has_value(); },
                  [this] { return m_settings.scratchRoot; },
                  [this] { return toWire(m_settings.defaultAgent); }}),
      m_telemetry([this](const QString &m, const QJsonObject &p, std::function<void(const RpcResult &)> done) { callRpc(m, p, std::move(done)); }, [this](const QString &id) { return m_agents.find(id); })
{
    connect(&m_telemetry, &TelemetryController::stored, this, &AppController::applySettings);
    // A run links to its agent only while the agent is there.
    connect(&m_agents, &QAbstractItemModel::modelReset, &m_routines, &sy::RoutinesController::rebuild);
    connect(&m_agents, &QAbstractItemModel::rowsInserted, &m_routines, &sy::RoutinesController::rebuild);
    connect(&m_agents, &QAbstractItemModel::rowsRemoved, &m_routines, &sy::RoutinesController::rebuild);
    // What was typed for a sign that is over stays; only the note that something was sent goes with it.
    connect(&m_circles, &CirclesController::ended, this, [this](const QString &id) {
        const QString key = "circles:" + id;
        m_tell.tidy(key);
    });
    connect(&m_collisions, &CollisionsController::gone, this, [this](const QString &id) { m_tell.tidy("collision:" + id + ':'); });
    connect(this, &AppController::countsChanged, &m_progress, &ProgressController::refresh);
    connect(&m_engineSwitch, &EngineSwitchController::answered, this, [this](const QJsonObject &session) {
        applyResult(QLatin1String(method::SessionsGet), {}, session, false);
    });
    connect(this, &AppController::settingsChanged, &m_limits, &LimitsController::settingsChanged);
    connect(&m_circles, &CirclesController::failed, this, &AppController::errorMessage);
    connect(&m_collisions, &CollisionsController::failed, this, &AppController::errorMessage);
    connect(this, &AppController::settingsChanged, &m_progress, &ProgressController::refresh);
    connect(this, &AppController::settingsChanged, this, [this] { m_ticketCheck.settingChanged(m_settings.received.value("ticket_check").toBool(true)); });
    // Core is asked about workers only while their panel is open, and not while the window is out of sight.
    connect(this, &AppController::panelChanged, this, [this] { m_workers.watch(m_panel == QLatin1String("workers") ? m_selected : QString()); });
    connect(this, &AppController::windowShownChanged, this, [this] { m_workers.setPaused(!m_windowShown); });
    connect(this, &AppController::windowShownChanged, this, [this] { m_reader.setWindowShown(m_windowShown); });
    // The dropdown of the orange bar follows the agents, and it and a side panel are never open together.
    const auto sessionsChanged = [this] {
        for (const Session &session : m_agents.all()) m_questions.sessionChanged(session);
    };
    connect(&m_agents, &QAbstractItemModel::dataChanged, this, sessionsChanged);
    connect(&m_agents, &QAbstractItemModel::rowsInserted, this, sessionsChanged);
    connect(&m_agents, &QAbstractItemModel::modelReset, this, sessionsChanged);
    // The list was read anew, after a reconnect: what was kept for agents that are gone goes.
    connect(&m_agents, &QAbstractItemModel::modelReset, this, [this] {
        QSet<QString> ids;
        for (const Session &session : m_agents.all()) ids.insert(session.id);
        m_questions.keepOnly(ids);
    });
    connect(this, &AppController::selectedAgentChanged, this, [this] { m_questions.setAgent(m_selected); });
    connect(this, &AppController::settingsChanged, this, [this] { m_connectorCards.setSettings(m_settings.toJson()); });
    connect(&m_connectorCards, &ConnectorsController::settingsStale, this, [this] { loadSettings(); });
    connect(&m_connectorCards, &ConnectorsController::loadFailed, this, [this](const QString &message) { setLoadError(QStringLiteral("connectors"), message); });
    connect(&m_connectorCards, &ConnectorsController::failed, this, &AppController::errorMessage);
    connect(&m_connectorCards, &ConnectorsController::copyRequested, this, [](const QString &text) { QGuiApplication::clipboard()->setText(text); });
    // Jira boards: the page is offered while Core has them and one is chosen, and is read only while it is on screen.
    connect(this, &AppController::settingsChanged, this, [this] {
        m_boards.setChosen(m_settings.received.value("jira_boards").toArray());
        if (m_section == QLatin1String("boards") && m_boards.supported() && !m_boards.listed()) setSection(QStringLiteral("inbox"));
    });
    const auto boardsShown = [this] { m_boards.setShown(m_windowShown && pageShown() && m_section == QLatin1String("boards")); };
    connect(this, &AppController::windowShownChanged, this, boardsShown);
    connect(this, &AppController::selectedAgentChanged, this, boardsShown);
    connect(&m_shells, &PlainTerminals::selectedChanged, this, boardsShown);
    connect(this, &AppController::viewChanged, this, boardsShown);
    connect(&m_boards, &BoardsController::agentRequested, this, [this](const QString &id) { openAgent(id, QStringLiteral("terminal")); });
    // An agent of a Jira ticket came, changed its state or went: the cards say which tickets have one.
    const auto ticketAgents = [this] {
        QStringList now;
        for (const Session &s : m_agents.all())
            if (s.sourceItemId.startsWith(QLatin1String("jira:"))) now << s.id + ' ' + QString::number(int(s.state));
        now.sort();
        if (const QString joined = now.join(','); joined != m_ticketAgents) {
            m_ticketAgents = joined;
            m_boards.boardsChanged();
        }
    };
    connect(&m_agents, &QAbstractItemModel::dataChanged, this, ticketAgents);
    connect(&m_agents, &QAbstractItemModel::rowsInserted, this, ticketAgents);
    connect(&m_agents, &QAbstractItemModel::rowsRemoved, this, ticketAgents);
    connect(&m_agents, &QAbstractItemModel::modelReset, this, ticketAgents);
    // Calendar and held notifications
    connect(this, &AppController::settingsChanged, this, [this] { m_calendar.setSettings(m_settings.received.value("calendar").toObject()); });
    connect(&m_calendar, &Calendar::openRequested, this, [this](const QString &url) { m_opener->openUrl(QUrl(url)); });
    connect(&m_hold, &Hold::failed, this, &AppController::errorMessage);
    connect(&m_connectorCards, &ConnectorsController::openLink, this, [this](const QString &url, const QString &yumdrake) {
        // The form's server may be a plain-http one on this computer that is not stored yet.
        if (const QString allowed = linkToOpen(url, jiraBase(), yumdrake); !allowed.isEmpty()) m_opener->openUrl(QUrl(allowed));
    });
    connect(&m_questions, &QuestionsController::openChanged, this, [this] { if (m_questions.open()) closePanel(); });
    connect(this, &AppController::panelChanged, this, [this] { if (!m_panel.isEmpty()) m_questions.close(); });
    connect(&m_questions, &QuestionsController::failed, this, [this](const QString &id, const QString &sentence, bool onScreen) {
        const auto s = m_agents.find(id);
        if (m_fromNotice.remove(id) && s) Q_EMIT notify(QStringLiteral("waiting_on_you"), s->name, sentence, id);
        else if (s && m_windowShown && pageShown() && m_section == QLatin1String("questions")) m_questionsPage.report(s->name + ": " + sentence);
        else if (s && !onScreen) Q_EMIT notify(QStringLiteral("waiting_on_you"), s->name, sentence, id);
    });
    connect(&m_questions, &QuestionsController::endedQuietly, this, [this](const QString &id) { m_fromNotice.remove(id); });
    // The Questions page follows the agents, what is sent for them, and their terminals.
    connect(this, &AppController::countsChanged, &m_questionsPage, &QuestionsPage::refresh);
    connect(&m_questions, &QuestionsController::changed, &m_questionsPage, &QuestionsPage::refresh);
    connect(&m_agentsFiltered, &AgentListModel::groupsChanged, &m_questionsPage, &QuestionsPage::refresh);
    connect(&m_questions, &QuestionsController::terminalOnly, this, [this](const QString &id, const QString &sentence) {
        if (const auto s = m_agents.find(id); s && m_fromNotice.remove(id)) Q_EMIT notify(QStringLiteral("waiting_on_you"), s->name, sentence, id);
    });
    connect(this, &AppController::countsChanged, &m_startPlan, &StartPlan::refresh);
    connect(this, &AppController::configChanged, &m_startPlan, &StartPlan::refresh);
    connect(this, &AppController::settingsChanged, &m_startPlan, &StartPlan::refresh);
    connect(&m_templates, &TemplatesController::changed, &m_startPlan, &StartPlan::refresh);
    m_agentsFiltered.setSearchRoles({"name", "branch", "host"});
    m_inboxFiltered.setSourceModel(&m_inbox);
    m_inboxFiltered.setSearchRoles({"title", "externalId", "readableId", "status"});
    m_inboxFiltered.setFilters({{"dismissed", false}});
    m_inboxFiltered.setExempt([this](const QString &id, const QString &role) {
        if (id != m_heldItem) return false;
        if (role == QLatin1String("seen")) return true;
        return role == QLatin1String("dismissed") && !m_putAway.contains(id) && !m_itemActions.draft(id).trimmed().isEmpty();
    });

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
        if (m_client.state() != CoreClient::State::Connected) m_copies.connectionLost();
        if (m_client.state() != CoreClient::State::Connected) {
            m_calendar.setSupported(false);
            m_hold.setSupported(false);
        }
        Q_EMIT connectionStateChanged();
        Q_EMIT updateChanged(); // the banner is only for a connected Core
    });
    connect(&m_client, &CoreClient::ready, this, [this] {
        loadAgentKinds(); // before the lists: they are told by these names
        m_reader.reset();
        m_templates.reload();
        m_pulls.setSupported(m_client.hasCapability(QStringLiteral("pulls")));
        m_connectorCards.setAwsSupported(m_client.hasCapability(QStringLiteral("aws_inbox")));
        m_search.setSupported(m_client.hasCapability(QStringLiteral("search")));
        m_progress.setSupported(m_client.hasCapability(QStringLiteral("progress")));
        m_circles.setSupported(m_client.hasCapability(QStringLiteral("circles")));
        m_collisions.setSupported(m_client.hasCapability(QStringLiteral("collisions")));
        m_limits.setSupported(m_client.hasCapability(QStringLiteral("limits")));
        m_engineSwitch.setSupported(m_client.hasCapability(QStringLiteral("engine_switch")));
        m_plan.setSupported(m_client.hasCapability(QStringLiteral("plan")));
        m_timeline.setSupported(m_client.hasCapability(QStringLiteral("timeline")));
        m_tunnels.setSupported(m_client.hasCapability(QStringLiteral("tunnels")));
        m_logReader.setSupported(m_client.hasCapability(QStringLiteral("logs")));
        m_boards.setSupported(m_client.hasCapability(QStringLiteral("jira_boards")));
        m_boards.setMoves(m_client.hasCapability(QStringLiteral("board_moves")));
        if (!m_boards.supported() && m_section == QLatin1String("boards")) setSection(QStringLiteral("inbox"));
        if ((m_section == QLatin1String("timeline") && !m_timeline.supported()) || (m_section == QLatin1String("logs") && !m_logReader.supported()))
            setSection(QStringLiteral("inbox"));
        if (!m_plan.supported() && m_section == QLatin1String("plan")) setSection(QStringLiteral("inbox")); // an older Core has no such screen
        m_ticketCheck.setSupported(m_client.hasCapability(QStringLiteral("ticket_check")));
        m_teach.setSupported(m_client.hasCapability(QStringLiteral("teach")));
        m_copies.setSupported(m_client.hasCapability(QStringLiteral("copies")));
        m_attachments.setSupported(m_client.hasCapability(QStringLiteral("attachments")));
        m_branches.setSupported(m_client.hasCapability(QStringLiteral("branches")));
        m_running.setSupported(m_client.hasCapability(QStringLiteral("running")));
        m_files.setSupported(m_client.hasCapability(QStringLiteral("files_seen")));
        m_toolbox.setSupported(m_client.hasCapability(QStringLiteral("toolbox")));
        m_account.setSupported(m_client.hasCapability(QStringLiteral("account")));
        m_bundles.setSupported(m_client.hasCapability(QStringLiteral("bundles")));
        m_servers.setDatabases(m_client.hasCapability(QStringLiteral("databases")));
        m_servers.setSupported(m_client.hasCapability(QStringLiteral("servers")));
        m_connections.setDatabases(m_client.hasCapability(QStringLiteral("databases")));
        m_connections.setSupported(m_client.hasCapability(QStringLiteral("saved_servers")));
        m_routines.setSupported(m_client.hasCapability(QStringLiteral("routines")));
        if (!m_routines.supported() && m_section == QLatin1String("routines")) setSection(QStringLiteral("inbox"));
        m_hold.setSupported(m_client.hasCapability(QStringLiteral("hold")));
        m_calendar.setSupported(m_client.hasCapability(QStringLiteral("calendar")));
        m_telemetry.setSupported(m_client.hasCapability(QStringLiteral("telemetry")));
        m_attachments.setBundles(m_bundles.supported(), [this](const QString &agent, const QString &path) {
            m_bundles.add(agent, path);
            if (agent == m_selected) setPanel(QStringLiteral("bundles"));
        });
    });
    // The pull request panel asks only while somebody can see it.
    connect(this, &AppController::windowShownChanged, this, [this] { m_pulls.setShown(m_windowShown); });
    connect(this, &AppController::countsChanged, &m_pulls, &PullsController::sessionsChanged);
    // The plan screen: read only while it is on screen; leaving it, or hiding the window, marks it seen
    // when "All agents" was what was shown (PlanController).
    // Each is read only while it is on screen.
    const auto instrumentsShown = [this] {
        const bool page = m_windowShown && pageShown();
        m_timeline.setShown(page && m_section == QLatin1String("timeline"));
        m_logReader.setShown(page && m_section == QLatin1String("logs"));
    };
    connect(this, &AppController::windowShownChanged, this, instrumentsShown);
    connect(this, &AppController::selectedAgentChanged, this, instrumentsShown);
    connect(&m_shells, &PlainTerminals::selectedChanged, this, instrumentsShown);
    connect(this, &AppController::viewChanged, this, instrumentsShown);
    connect(&m_timeline, &TimelineController::agentRequested, this, [this](const QString &id) { openAgent(id, QStringLiteral("terminal")); });
    connect(&m_tunnels, &TunnelsController::linkRequested, this, [this](const QString &url) { openWebLink(url); });
    connect(&m_tunnels, &TunnelsController::copyRequested, this, [](const QString &text) { QGuiApplication::clipboard()->setText(text); });
    connect(&m_logReader, &LogReaderController::copyRequested, this, [](const QString &text) { QGuiApplication::clipboard()->setText(text); });
    const auto planShown = [this] {
        m_plan.setWindowShown(m_windowShown);
        m_plan.setShown(m_windowShown && pageShown() && m_section == QLatin1String("plan"));
        m_plan.setSettingsShown(m_windowShown && pageShown() && m_section == QLatin1String("settings")
                                && m_settingsSection == QLatin1String("general"));
    };
    connect(this, &AppController::windowShownChanged, this, planShown);
    connect(this, &AppController::selectedAgentChanged, this, planShown);
    connect(this, &AppController::viewChanged, this, planShown);
    connect(&m_plan, &PlanController::agentRequested, this, &AppController::openAgent);
    connect(&m_plan, &PlanController::chose, this, [this](const QString &id) {
        if (m_view) m_view->setPlanAgent(id);
    });
    connect(&m_agents, &QAbstractItemModel::modelReset, &m_plan, &PlanController::agentsChanged);
    connect(&m_agents, &QAbstractItemModel::dataChanged, &m_plan, &PlanController::agentsChanged);
    connect(&m_agents, &QAbstractItemModel::rowsInserted, &m_plan, &PlanController::agentsChanged);
    connect(&m_agents, &QAbstractItemModel::rowsRemoved, &m_plan, &PlanController::agentsChanged);
    connect(&m_plan, &PlanController::answerRequested, this, [this](const QString &id) {
        openAgent(id, QStringLiteral("terminal"));
        if (!m_questions.open()) m_questions.toggle();
    });
    connect(&m_plan, &PlanController::workerRequested, this, [this](const QString &id, const QString &worker) {
        openAgent(id, QStringLiteral("workers"));
        m_workers.select(worker);
    });
    connect(&m_plan, &PlanController::linkRequested, this, [this](const QString &url) { openWebLink(url); });
    // A late answer does not take an owner who has moved on.
    connect(&m_pulls, &PullsController::urlSet, this, [this](const QString &id) {
        if (m_selected == id) return openAgent(id, QStringLiteral("pull"));
        if (const auto s = m_agents.find(id)) Q_EMIT notify(QStringLiteral("pull_url_set"), s->name, QStringLiteral("The pull request is followed now."), id);
    });
    connect(&m_agents, &QAbstractItemModel::modelReset, this, &AppController::lookForOpenCode);
    connect(&m_agents, &QAbstractItemModel::rowsInserted, this, &AppController::lookForOpenCode);
    // What C++ words by a kind's name is worded again.
    connect(this, &AppController::agentKindsChanged, &m_plan, &PlanController::agentsChanged);
    connect(&m_client, &CoreClient::ready, this, &AppController::onReady);
    connect(&m_client, &CoreClient::eventReceived, this, &AppController::onEvent);
}

AppController::~AppController() = default;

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
    m_questions.probe();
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
        m_collisions.sessionsRead();
        if (!m_selected.isEmpty() && !m_agents.find(m_selected)) { m_selected.clear(); Q_EMIT selectedAgentChanged(); }
        emitCounts();
        Q_EMIT selectedAgentChanged();
        restoreView();
    });
    refreshInbox();
    loadProjects();
    load(method::HostsList, "hosts", {}, [this](const QJsonValue &v) {
        QList<Host> list;
        for (const auto &x : v.toArray()) if (const auto h = Host::fromJson(x.toObject())) list << *h;
        m_hosts.sync(list);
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
    loadSettings();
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

bool AppController::isLocalProject(const QString &path) const
{
    for (const Session &s : m_agents.all())
        if (s.repoPath == path && !isLocalHost(s.host)) return false;
    return !path.isEmpty();
}

void AppController::loadProjects()
{
    m_client.call(QLatin1String(method::ProjectsList), {}, this, [this](const RpcResult &r) {
        if (!r.ok && r.errorCode != error_code::MethodNotFound) { setLoadError(QStringLiteral("projects"), r.errorMessage); return; }
        setLoadError(QStringLiteral("projects"), {});
        if (m_projectsSupported != r.ok) { m_projectsSupported = r.ok; Q_EMIT configChanged(); }
        applyProjects(r.ok ? r.result : QJsonValue(QJsonArray()));
    });
}

void AppController::applyProjects(const QJsonValue &list)
{
    QMap<QString, QString> colors;
    for (const auto &entry : list.toArray()) colors.insert(entry.toObject().value("path").toString(), entry.toObject().value("color").toString());
    m_agentsFiltered.setColors(colors);
}

void AppController::setPinned(const QString &id, bool pinned)
{
    callRpc(QLatin1String(method::SessionsPin), {{"id", id}, {"pinned", pinned}}, [this](const RpcResult &r) {
        if (!r.ok) Q_EMIT errorMessage(r.errorMessage);
    });
}

void AppController::setProjectColor(const QString &repoPath, const QString &color)
{
    const QJsonValue value = color.isEmpty() ? QJsonValue(QJsonValue::Null) : QJsonValue(color);
    callRpc(QLatin1String(method::ProjectsSetColor), {{"path", repoPath}, {"color", value}}, [this](const RpcResult &r) {
        if (!r.ok) Q_EMIT errorMessage(r.errorMessage);
    });
}

void AppController::setGroupBy(const QString &groupBy)
{
    m_agentsFiltered.setGroupBy(groupBy);
    if (m_view) m_view->setGroupAgentsBy(this->groupBy());
    Q_EMIT viewChanged();
}

void AppController::loadSettings()
{
    load(method::SettingsGet, "settings", {}, [this](const QJsonValue &v) {
        applySettings(v.toObject());
    });
}

void AppController::showConnector(const QString &service)
{
    const auto show = [this, service] {
        m_connectorCards.focus(service);
        setSettingsSection(service == QLatin1String("onepassword") ? QStringLiteral("credentials") : QStringLiteral("sources"));
        leaveForPage();
        setSection(QStringLiteral("settings"));
    };
    // Only the global files lose edits when their page is left; everything else stays while the app runs.
    if (m_toolFiles.dirty()) requestLeave(show);
    else show();
}

void AppController::showWaiting()
{
    const auto show = [this] {
        leaveForPage();
        setSection(QStringLiteral("questions"));
    };
    if (m_toolFiles.dirty()) requestLeave(show);
    else show();
}

void AppController::showRoutine(const QString &name)
{
    const auto show = [this, name] {
        leaveForPage();
        setSection(QStringLiteral("routines"));
        m_routines.focus(name);
    };
    if (m_toolFiles.dirty()) requestLeave(show);
    else show();
}

/// Told only when something differs, so that a reload does not disturb an open page.
void AppController::applySettings(const QJsonObject &stored)
{
    if (stored == m_settings.received) return;
    const QString server = m_settings.yumdrakeUrl;
    m_settings = Settings::fromJson(stored);
    Q_EMIT settingsChanged();
    // Whether the open agent's run has a link depends on the server.
    if (m_settings.yumdrakeUrl != server && !m_selected.isEmpty()) Q_EMIT selectedAgentChanged();
}

void AppController::saveSettings(const QVariantMap &patch, const QJSValue &callback)
{
    const QJsonObject base = m_settings.toJson();
    QJsonObject wanted = base;
    const QJsonObject edited = QJsonObject::fromVariantMap(patch);
    for (auto it = edited.begin(); it != edited.end(); ++it) wanted.insert(it.key(), it.value());
    QJSValue cb = callback;
    auto report = [cb](bool ok, const QString &message) mutable { if (cb.isCallable()) cb.call({ok, message}); };
    callRpc(QLatin1String(method::SettingsGet), {}, [this, base, wanted, report](const RpcResult &stored) mutable {
        if (!stored.ok) { report(false, stored.errorMessage); return; }
        const QJsonObject fresh = stored.result.toObject();
        // The whole object with the changes on top: an older Core may store what it is sent as all of the settings.
        QJsonObject merged = sy::connectors::rebased(wanted, base, fresh);
        // `calendar` is replaced whole and has its own switches (calendar.h): Core keeps what it is not sent.
        QJsonObject kept = fresh;
        merged.remove("calendar");
        kept.remove("calendar");
        if (merged == kept) {
            applySettings(fresh);
            report(true, {});
            return;
        }
        callRpc(QLatin1String(method::SettingsSave), {{"settings", merged}}, [report](const RpcResult &r) mutable { report(r.ok, r.errorMessage); });
    });
}

QVariantMap AppController::rebasedSettings(const QVariantMap &draft, const QVariantMap &old, const QVariantMap &newer) const
{
    return sy::connectors::rebased(QJsonObject::fromVariantMap(draft), QJsonObject::fromVariantMap(old), QJsonObject::fromVariantMap(newer)).toVariantMap();
}

void AppController::refreshInbox(const QJSValue &callback)
{
    Q_UNUSED(callback)
    load(method::InboxList, "inbox", {{"include_dismissed", true}}, [this](const QJsonValue &v) {
        QList<SourceItem> list;
        for (const auto &x : v.toArray()) if (const auto s = SourceItem::fromJson(x.toObject())) list << *s;
        m_inbox.sync(list);
        m_reader.listRead();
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
    m_questions.forget(id);
    emitCounts();
    Q_EMIT agentRemoved(id);
}

QVariantMap AppController::aboutAgent(const Session &s) const
{
    QStringList meta;
    if (const auto item = m_inbox.find(s.sourceItemId)) meta << readableId(*item);
    if (!s.repoPath.isEmpty()) meta << m_agentsFiltered.projectOf(s);
    if (!s.host.isEmpty() && s.host != QLatin1String("local")) meta << s.host;
    return {{"name", s.name}, {"meta", meta.join(QStringLiteral(" \u00b7 "))}, {"color", m_agentsFiltered.colorOf(s.repoPath)}};
}

QVariantList AppController::jump(const QString &query, const QVariantList &pages) const
{
    QList<JumpEntry> entries;
    auto add = [&](const QString &group, const QString &kind, const QString &id, const QString &title) -> JumpEntry & {
        JumpEntry e;
        e.group = group; e.kind = kind; e.id = id; e.title = title;
        entries << e;
        return entries.last();
    };
    for (const Session &s : m_agents.all()) {
        const auto item = m_inbox.find(s.sourceItemId);
        const QString project = s.repoPath.isEmpty() ? QString() : m_agentsFiltered.projectOf(s);
        const QString ticket = item ? readableId(*item) : QString();
        QStringList note{ticket, project};
        note.removeAll(QString());
        const bool waiting = s.state == SessionState::WaitingOnMe && !isFinishedTurn(s);
        JumpEntry &agent = add("Agents", "agent", s.id, s.name);
        agent.note = note.join(QStringLiteral(" \u00b7 "));
        agent.words = QStringList{ticket, project, s.branch, item ? item->title : QString()}.join(' ');
        agent.waiting = waiting;
        agent.used = int(m_recent.indexOf(s.id)) + 1;
        agent.latest = s.lastEventAt.isValid() ? s.lastEventAt : s.createdAt;
        const auto ask = askOf(s);
        // A permission is offered Yes here only when it is brief: its whole command is what the owner reads.
        const bool yesOffered = ask && (ask->kind == AgentAsk::Kind::Permission ? ask->brief : ask->kind == AgentAsk::Kind::Message);
        if (ask && ask->yesNo && !ask->incomplete && yesOffered) {
            const QVariantList buttons = m_questions.controlsOf(s.id).value("buttons").toList();
            if (!buttons.isEmpty() && buttons.first().toMap().value("enabled").toBool()) {
                // The question too: the yes goes to the one that was shown.
                JumpEntry &yes = add("Do", "yes", s.id + '/' + ask->questionId, "Answer Yes to " + s.name);
                yes.note = ticket;
                const QString shown = ask->detail.isEmpty() ? ask->title : ask->detail;
                yes.detail = ask->kind == AgentAsk::Kind::Permission ? shown : shown.simplified().left(200);
                yes.words = agent.words;
                yes.waiting = true;
            }
        }
        if (s.state != SessionState::Done && s.state != SessionState::Failed) {
            JumpEntry &finish = add("Do", "finish", s.id, "Finish " + s.name);
            finish.words = agent.words;
        }
    }
    for (const auto &value : m_templates.list()) {
        const QVariantMap t = value.toMap();
        add("Do", "template", t.value("key").toString(), "New agent: " + t.value("name").toString()).words = QStringLiteral("template");
    }
    for (const SourceItem &i : m_inbox.all()) {
        if (i.dismissed) continue;
        JumpEntry &item = add("Inbox", "item", i.id, i.title);
        item.note = readableId(i);
        item.words = item.note + ' ' + toWire(i.source);
        item.latest = i.updatedAt;
    }
    // Always offered, with what was typed as its task.
    const QString typed = query.trimmed();
    // The usual actions, in this order.
    int order = 10;
    auto action = [&](const QString &kind, const QString &title) {
        JumpEntry &e = add("Do", kind, {}, title);
        e.withEmptyField = true;
        e.latest = QDateTime::fromSecsSinceEpoch(order--);
        return &e;
    };
    JumpEntry *create = action("new", typed.isEmpty() ? QStringLiteral("New agent") : QStringLiteral("New agent: \u201c%1\u201d").arg(typed));
    create->id = typed;
    create->shortcut = QStringLiteral("Ctrl+N");
    action("questions", "Questions");
    if (m_boards.listed()) action("boards", "Jira boards");
    if (m_plan.supported()) action("plan", "Plan");
    if (m_timeline.supported()) action("timeline", "Timeline");
    if (m_logReader.supported()) action("logs", "Open a log\u2026");
    if (m_teach.supported()) {
        // The projects of this computer: the repos and the folders agents came from.
        QSet<QString> projects;
        for (const RepoConfig &r : m_repos) projects.insert(r.path);
        for (const Session &s : m_agents.all())
            if (isLocalHost(s.host) && !s.repoPath.isEmpty()) projects.insert(s.repoPath);
        for (const QString &path : std::as_const(projects))
            add("Do", "teach", path, QStringLiteral("What agents should know: %1").arg(path.section('/', -1))).note = path;
    }
    if (m_routines.supported()) action("routines", "Routines");
    if (m_copies.supported()) action("disk", "Free disk space");
    if (m_branches.supported()) action("branches", "Branches of all agents");
    action("refresh", "Refresh Inbox");
    if (m_search.supported()) action("search", "Search old work");
    if (m_updateSupported) action("update", "Check for updates");
    for (const QVariant &page : pages) {
        const QVariantMap p = page.toMap();
        add("Settings", "settings", p.value("id").toString(), p.value("label").toString()).words = QStringLiteral("settings");
    }
    QVariantList out;
    for (const JumpEntry &e : jumpMatches(entries, query))
        out << QVariantMap{{"group", e.group}, {"kind", e.kind}, {"id", e.id}, {"title", e.title}, {"note", e.note},
                           {"detail", e.detail}, {"shortcut", e.shortcut}, {"waiting", e.waiting}};
    return out;
}

void AppController::answerYes(const QString &entry)
{
    const QString id = entry.section('/', 0, 0);
    const auto ask = m_questions.ask(id);
    // Checked again now: the question may have changed since the entry was listed.
    const bool yesOffered = ask && (ask->kind != AgentAsk::Kind::Permission || ask->brief);
    if (ask && ask->yesNo && !ask->incomplete && yesOffered && ask->questionId == entry.section('/', 1)) m_questions.answerAgent(sy::answer::yes(), id);
}

void AppController::answerFromNotice(const QString &id, const QJsonObject &answer)
{
    // While one is on the way nothing else is sent, and that one's outcome stays its own.
    if (!m_questions.busy(id)) m_fromNotice.insert(id);
    m_questions.answerAgent(answer, id);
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
    case Event::Type::SessionChanged: {
        // Progress alone moves one row and the step list: agents report often.
        auto withoutProgress = [](Session s) {
            s.progress.reset();
            return s.toJson();
        };
        const auto before = m_agents.find(event.session.id);
        const bool onlyProgress = before && before->progress != event.session.progress && withoutProgress(*before) == withoutProgress(event.session);
        m_agents.upsert(event.session);
        m_progress.took(event.session);
        m_circles.took(event.session);
        m_collisions.took(event.session);
        m_limits.sessionChanged(event.session);
        m_files.sessionChanged(event.session);
        if (onlyProgress) {
            m_progress.refresh();
            break;
        }
        emitCounts();
        if (event.session.id == m_selected) Q_EMIT selectedAgentChanged();
        break;
    }
    case Event::Type::SessionRemoved:
        m_circles.removed(event.id);
        m_tell.forgetReceiver(event.id);
        dropAgent(event.id);
        break;
    case Event::Type::InboxChanged:
        refreshInbox();
        break;
    case Event::Type::TicketCheckChanged:
        m_ticketCheck.take(event.data);
        break;
    case Event::Type::ServersChanged:
        m_servers.serversChanged(event.data.value("session_id").toString());
        break;
    case Event::Type::SavedServersChanged:
        m_connections.reload();
        break;
    case Event::Type::RoutinesChanged:
        m_routines.reload();
        break;
    case Event::Type::TunnelsChanged:
        m_tunnels.tunnelsChanged();
        break;
    case Event::Type::LogChanged:
        m_logReader.logChanged(event.data.value("file").toObject());
        break;
    case Event::Type::LogFilterChanged:
        m_logReader.filterChanged(event.data.value("id").toString(), event.data.value("filter").toObject());
        break;
    case Event::Type::BoardsChanged:
        m_boards.boardsChanged();
        break;
    case Event::Type::PlanChanged:
        m_plan.planChanged();
        break;
    case Event::Type::LimitsChanged:
        m_limits.took(event.data);
        break;
    case Event::Type::TerminalType:
        m_limits.typeRequested(event.data);
        break;
    case Event::Type::CollisionsChanged:
        m_collisions.refresh();
        break;
    case Event::Type::CopiesChanged:
        m_copies.take(event.data);
        break;
    case Event::Type::BranchesChanged:
        m_branches.reload();
        break;
    case Event::Type::RunningChanged:
        m_running.reload(); // nothing while the card is not looked at
        break;
    case Event::Type::ToolboxChanged:
        m_toolbox.toolboxChanged(event.data.value("session_id").toString());
        break;
    case Event::Type::BundleChanged:
        m_bundles.bundleChanged(event.data);
        break;
    case Event::Type::TeachChanged:
        m_teach.projectChanged(event.data.value("project").toString(), event.data.value("open").toInt());
        break;
    case Event::Type::PullRequestChanged:
        m_pulls.take(event.data);
        break;
    case Event::Type::SearchIndexChanged:
        m_search.indexChanged(event.data);
        break;
    case Event::Type::TemplatesChanged:
        m_templates.reload();
        break;
    case Event::Type::ProjectsChanged:
        loadProjects();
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
    case Event::Type::CalendarChanged:
        m_calendar.refresh();
        break;
    case Event::Type::HoldChanged:
        m_hold.refresh();
        break;
    case Event::Type::ConnectorsChanged:
        refreshConnectors();
        loadSettings(); // a connect or a disconnect changes them
        break;
    case Event::Type::Notice:
        Q_EMIT notify(toWire(event.noticeKind), event.title, event.body, event.sessionId,
                      event.noticeKind == NoticeKind::ConnectorRefused ? m_connectorCards.noticeService(event.connector, event.title) : QString(),
                      event.questionId);
        break;
    }
}

// ---- calls --------------------------------------------------------------------------------------------

void AppController::callRpc(const QString &method, QJsonObject params, std::function<void(const RpcResult &)> done)
{
    m_client.call(method, params, this, [this, method, params, done](const RpcResult &r) {
        if (r.ok) applyResult(method, params, r.result);
        done(r);
    });
}

void AppController::applyResult(const QString &method, const QJsonObject &params, const QJsonValue &result, bool select)
{
    auto upsertSession = [this](const QJsonObject &o) {
        if (const auto s = Session::fromJson(o)) { m_agents.upsert(*s); emitCounts(); if (s->id == m_selected) Q_EMIT selectedAgentChanged(); }
    };
    if (method == QLatin1String(method::ProjectsSetColor)) {
        applyProjects(result);
    } else if (method == QLatin1String(method::SessionsPin) || method == QLatin1String(method::SessionsCirclesQuiet)) {
        upsertSession(result.toObject());
    } else if (method == QLatin1String("search.continue")) {
        upsertSession(result.toObject());
        const QString id = result.toObject().value("id").toString();
        if (pageShown() && m_section == QLatin1String("search")) selectAgent(id);
        else if (const auto s = m_agents.find(id)) Q_EMIT notify(QStringLiteral("search_continued"), s->name, QStringLiteral("The conversation was continued."), id);
    } else if (method == QLatin1String(method::SessionsCreate)) {
        upsertSession(result.toObject());
        if (select) selectAgent(result.toObject().value("id").toString());
        // A sourced agent changes the inbox row ("agent already working on this"): at once, and then as Core lists it.
        if (const QString source = params.value("source_item_id").toString(); !source.isEmpty()) {
            if (auto item = m_inbox.find(source)) {
                item->sessionId = result.toObject().value("id").toString();
                m_inbox.upsert(*item);
            }
            refreshInbox();
        }
    } else if (method == QLatin1String(method::SessionsRetry) || method == QLatin1String(method::SessionsGraduate)
               || method == QLatin1String(method::SessionsGet)) {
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
    } else if (method == QLatin1String(method::InboxMarkSeen) || method == QLatin1String(method::InboxDismiss)) {
        if (const auto i = SourceItem::fromJson(result.toObject())) { m_inbox.upsert(*i); emitCounts(); }
    } else if (method == QLatin1String(method::InboxOpen) || method == QLatin1String(method::InboxDigest)) {
        // Never brings back an item that left the list, nor one that was dismissed meanwhile.
        if (auto i = SourceItem::fromJson(result.toObject())) {
            if (const auto before = m_inbox.find(i->id)) {
                i->dismissed = i->dismissed || before->dismissed;
                m_inbox.upsert(*i);
                emitCounts();
            }
        }
    } else if (method == QLatin1String(method::InboxRefresh) || method == QLatin1String(method::InboxDismissMany)) {
        refreshInbox();
    } else if (method == QLatin1String(method::SettingsSave)) {
        const QJsonObject aws = m_connectorCards.settings().value("aws").toObject();
        applySettings(result.toObject());
        // The profiles' switches, the regions and the price follow what was saved.
        m_connectorCards.awsSaved(aws);
        if (m_programsState != QLatin1String("idle") && m_programsState != QLatin1String("unsupported")) refreshPrograms();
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
            m_hosts.sync(list);
            Q_EMIT configChanged();
        });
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
    req.host = wireString(r, "host");
    req.firstPrompt = wireString(r, "firstPrompt");
    if (r.contains("remoteControl")) req.remoteControl = r.value("remoteControl").toBool();
    req.attachments = r.value("attachments").toStringList();
    req.bundles = r.value("bundles").toStringList();
    call(method::SessionsCreate, req.toJson().toVariantMap(), callback);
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

void AppController::selectAgent(const QString &id) { select(id, {}); }

void AppController::select(const QString &id, const QString &panel)
{
    if (!id.isEmpty()) m_shells.deselect(); // an agent and a terminal are never on screen together
    if (m_selected == id) return;
    m_selected = id;
    if (m_client.state() == CoreClient::State::Connected) registerTerminalHost();
    if (m_view) m_view->setSelectedAgent(id);
    if (!id.isEmpty()) {
        m_recent.removeAll(id);
        m_recent << id;
        while (m_recent.size() > 20) m_recent.removeFirst();
        if (m_view) m_view->setRecentAgents(m_recent);
    }
    closePanel(); // before the new agent is told, so it is never drawn with the last one's panel
    // Known to whoever is told of the agent: its terminal does not take the keyboard under a panel.
    m_panel = panel;
    Q_EMIT selectedAgentChanged();
    if (!panel.isEmpty()) Q_EMIT panelChanged();
}

void AppController::openAgent(const QString &id, const QString &panel)
{
    const QString name = panel == QLatin1String("terminal") ? QString() : panel;
    if (id != m_selected) select(id, name);
    else setPanel(name);
    if (panel == QLatin1String("terminal")) Q_EMIT terminalAsked(id);
}

void AppController::togglePanel(const QString &name)
{
    if (!m_selected.isEmpty()) setPanel(m_panel == name ? QString() : name);
}

void AppController::askEngine(const QString &id)
{
    m_engineAskId = id;
    Q_EMIT engineAskChanged();
}

void AppController::engineAskTaken()
{
    m_engineAskId.clear();
    Q_EMIT engineAskChanged();
}

void AppController::setPanel(const QString &name)
{
    if (m_panel == name) return;
    m_panel = name;
    Q_EMIT panelChanged();
}

void AppController::showInbox() { leaveForPage(); }

void AppController::leaveForPage()
{
    m_shells.deselect(); // a terminal is in front of the page too
    selectAgent({});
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
    // The engines of the agent, and the switch under way (docs/api.md "Switching the engine").
    m["engines"] = m_engineSwitch.tabs(s);
    m["switchPhase"] = s.switching ? toWire(s.switching->phase) : QString();
    m["switchTo"] = s.switching ? toWire(s.switching->to) : QString();
    m["switchGaps"] = s.switching ? s.switching->gaps : QStringList();
    // The switch at a limit of this agent; absent while it follows Settings.
    if (s.onLimit) m["ownLimit"] = s.onLimit->toJson().toVariantMap();
    // Work or an open dialog: a switch then asks when (docs/api.md "Switching the engine").
    m["atWork"] = s.state == SessionState::Running || s.question || s.waitingReason == WaitingReason::Terminal;
    m["isScratch"] = s.workspaceKind == WorkspaceKind::Scratch;
    m["routine"] = s.routine ? sy::shownText(s.routine->name) : QString();
    m["path"] = s.path;
    m["otherAgentsNote"] = sy::otherAgentsLine(s.otherAgents);
    m["openedByNote"] = sy::openedByLine(s);
    m["repoPath"] = s.repoPath;
    m["branch"] = s.branch;
    m["baseBranch"] = s.baseBranch;
    m["graduatedTo"] = s.graduatedTo;
    m["failureReason"] = s.failureReason;
    m["state"] = toWire(s.state);
    m["stateLabel"] = stateLabel(s.state);
    m["group"] = stateGroup(s.state);
    m["waitingReason"] = s.waitingReason ? toWire(*s.waitingReason) : QString();
    m["waitingWords"] = s.state == SessionState::WaitingOnMe ? waitingWords(s) : QString();
    m["workingSince"] = s.progress && s.progress->workingSince.isValid() ? double(s.progress->workingSince.toMSecsSinceEpoch()) : 0.0;
    m["waitingShortWords"] = s.state == SessionState::WaitingOnMe ? waitingShortWords(s) : QString();
    m["finishedTurn"] = isFinishedTurn(s);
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
    m["account"] = s.account ? s.account->toVariantMap() : QVariantMap();
    m["running"] = s.running;
    m["sourceItemId"] = s.sourceItemId;
    if (const auto item = m_inbox.find(s.sourceItemId)) {
        m["sourceTitle"] = item->title;
        m["sourceUrl"] = item->url;
        m["sourceKind"] = toWire(item->source);
        m["sourceLinkLabel"] = linkLabel(toWire(item->source), item->url);
        m["sourceExternalId"] = shortId(item->source, item->externalId);
    } else {
        m["sourceTitle"] = QString();
        m["sourceUrl"] = QString();
        m["sourceKind"] = QString();
        m["sourceLinkLabel"] = QString();
        m["sourceExternalId"] = QString();
    }
    return m;
}

QVariantMap AppController::selectedAgent() const
{
    const auto s = m_agents.find(m_selected);
    return s ? agentMap(*s) : QVariantMap();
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

QVariantMap AppController::inboxItem(const QString &id) const
{
    const auto i = m_inbox.find(id);
    if (!i) return {};
    return {{"id", i->id}, {"source", toWire(i->source)}, {"externalId", i->externalId}, {"url", i->url}, {"title", i->title},
            {"body", i->body}, {"status", i->status}, {"seen", i->seen}, {"dismissed", i->dismissed}, {"sessionId", i->sessionId},
            {"changes", i->changes}, {"updatedAt", i->updatedAt}};
}

void AppController::holdInboxItem(const QString &id)
{
    if (id == m_heldItem) return;
    const bool before = !m_heldItem.isEmpty();
    m_heldItem = id;
    m_putAway.remove(id);
    // Later: this is called while the list tells of a change of its rows.
    if (before) QMetaObject::invokeMethod(&m_inboxFiltered, &ListFilterModel::refilter, Qt::QueuedConnection);
}

void AppController::setInboxFilter(const QString &source, bool unseenOnly, bool showDismissed)
{
    m_heldItem.clear(); // what the owner filters out goes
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
    m_toolsOpen = m_view->toolsOpen();
    m_plan.setChoice(m_view->planAgent());
    m_boards.setAssigneeChoices(m_view->boardAssignees());
    m_boards.keepAssignee = [this](quint64 board, const QVariantMap &choice) { if (m_view) m_view->setBoardAssignee(board, choice); };
    setTheme(m_view->theme());
    m_skillFilters = m_view->skillFilters();
    const auto f = m_view->inboxFilter();
    setInboxFilter(f.value("source").toString(), f.value("unseenOnly").toBool(), f.value("showDismissed").toBool());
    setAgentSearch(m_view->agentSearch());
    m_recent = m_view->recentAgents();
    m_agentsFiltered.setGroupBy(m_view->groupAgentsBy());
    m_shells.restore(m_view->terminals());
    m_shells.keep = [this] { if (m_view) m_view->setTerminals(m_shells.saved()); };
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
    // A project's panel is not opened again at the next start: the project was chosen for that moment.
    if (m_view && section != QLatin1String("teach")) m_view->setSection(section);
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
void AppController::setToolsOpen(bool open)
{
    if (m_toolsOpen == open) return;
    m_toolsOpen = open;
    if (m_view) m_view->setToolsOpen(open);
    Q_EMIT viewChanged();
}
void AppController::setSkillFilters(const QVariantMap &filters)
{
    if (m_skillFilters == filters) return;
    m_skillFilters = filters;
    if (m_view) m_view->setSkillFilters(filters);
    Q_EMIT viewChanged();
}
QString AppController::linkLabel(const QString &sourceKind, const QString &url) const
{
    const auto kind = fromWire<SourceKind>(sourceKind);
    if (!kind || sourceLinkToOpen(*kind, url, jiraBase(), m_settings.yumdrakeUrl).isEmpty()) return {};
    return sourceLinkLabel(*kind);
}

bool AppController::openWebLink(const QString &url)
{
    const QString allowed = linkToOpen(url, jiraBase(), m_settings.yumdrakeUrl);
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

QVariantList AppController::bundleReceivers(const QString &itemId) const
{
    QVariantList own, others;
    for (const Session &s : m_agents.all()) {
        if (s.state == SessionState::Done || s.state == SessionState::Failed) continue;
        (s.sourceItemId == itemId ? own : others) << QVariantMap{{"id", s.id}, {"name", s.name}};
    }
    return own + others;
}

QString AppController::editor() const
{
    if (const QString code = m_opener->vsCode(); !code.isEmpty()) return code;
    // Never the desktop's default for the file: an agent's script or launcher must not run by a click.
    for (const char *name : {"kate", "kwrite"})
        if (const QString found = QStandardPaths::findExecutable(QLatin1String(name)); !found.isEmpty()) return found;
    return {};
}

bool AppController::openAgentFile(const QString &agentId, const QString &path)
{
    const auto s = m_agents.find(agentId);
    const QString program = editor();
    if (!s || !isLocalHost(s->host) || path.isEmpty() || program.isEmpty()) return false;
    const QString file = QDir::cleanPath(path.startsWith('/') ? path : s->path + '/' + path);
    return m_opener->start(program, {file});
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

void AppController::loadAgentKinds(int attempt)
{
    if (!kindsSupported()) {
        // An older Core is not asked: the two built in.
        agent_kinds::set({});
        Q_EMIT agentKindsChanged();
        return;
    }
    Q_EMIT agentKindsChanged(); // the capability
    m_client.call(QLatin1String(method::AgentsKinds), {}, this, [this, attempt](const RpcResult &r) {
        if (!r.ok) {
            if (attempt < 3) QTimer::singleShot(5000, this, [this, attempt] { loadAgentKinds(attempt + 1); });
            return;
        }
        agent_kinds::set(agent_kinds::parse(r.result.toObject().value("kinds")));
        Q_EMIT agentKindsChanged();
    });
}

QVariantList AppController::agentKinds() const
{
    QVariantList out;
    for (const KindInfo &info : agent_kinds::all()) out << info.toMap();
    return out;
}

QVariantMap AppController::kindByWire() const
{
    QVariantMap out;
    for (const KindInfo &info : agent_kinds::all()) out.insert(info.wire, info.toMap());
    return out;
}

void AppController::lookForOpenCode()
{
    if (m_openCodeNotice || m_openCodeNoticeDone || (m_view && m_view->openCodeNoticeSeen())) return;
    for (const Session &session : m_agents.all()) {
        if (session.agent.word() != QLatin1String("opencode")) continue;
        m_openCodeNotice = true;
        Q_EMIT openCodeNoticeChanged();
        return;
    }
}

void AppController::dismissOpenCodeNotice()
{
    m_openCodeNotice = false;
    m_openCodeNoticeDone = true;
    if (m_view) m_view->setOpenCodeNoticeSeen();
    Q_EMIT openCodeNoticeChanged();
}

bool AppController::engineNoticeSeen(const QString &engine) const
{
    return m_engineNoticesSeen.contains(engine) || (m_view && m_view->engineNoticeSeen(engine));
}

void AppController::setEngineNoticeSeen(const QString &engine)
{
    m_engineNoticesSeen.insert(engine);
    if (m_view) m_view->setEngineNoticeSeen(engine);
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
        m_endingConfirmed = false;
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
    m_endingConfirmed = false;
    m_installRequested = false;
    if (m_client.state() == CoreClient::State::Connected) registerTerminalHost();
    evaluateVersions();
    Q_EMIT updateChanged();
}

QString AppController::unsavedWork() const
{
    QStringList what;
    if (m_templates.hasUnsaved()) what << QStringLiteral("A template is not saved.");
    if (m_itemActions.hasDrafts()) what << QStringLiteral("A comment you typed was not sent.");
    if (m_ticketCheck.hasUnsaved()) what << QStringLiteral("A question for a ticket you changed was not posted.");
    if (m_teach.hasUnsaved()) what << QStringLiteral("A line for agents you changed was not added.");
    if (m_tell.hasTyped()) what << QStringLiteral("Words for an agent are not sent.");
    if (!m_unsavedSettings.isEmpty()) {
        QStringList names(m_unsavedSettings.begin(), m_unsavedSettings.end());
        names.sort();
        what << QStringLiteral("Settings are not saved: %1.").arg(names.join(QStringLiteral(", ")));
    }
    return what.join(' ');
}

void AppController::requestLeave(std::function<void()> proceed, std::function<void()> cancelled)
{
    if (!m_toolFiles.dirty() && unsavedWork().isEmpty()) { proceed(); return; }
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

void AppController::leftToRight(QQuickTextDocument *document)
{
    if (!document) return;
    QTextDocument *text = document->textDocument();
    QTextOption option = text->defaultTextOption();
    option.setTextDirection(Qt::LeftToRight);
    option.setAlignment(Qt::AlignLeft | Qt::AlignTop | Qt::AlignAbsolute);
    text->setDefaultTextOption(option);
}

QStringList AppController::workingAgentNames() const
{
    QStringList names;
    for (const auto &a : m_agents.all())
        if (a.state == SessionState::Running || a.state == SessionState::Preparing) names << (a.name.isEmpty() ? a.id : a.name);
    return names;
}

void AppController::askBeforeStopping(const QString &reason, std::function<void()> proceed, std::function<void()> cancelled, bool agents)
{
    // The open terminals of this app end with it, whatever happens to the agents.
    const auto names = agents ? workingAgentNames() : QStringList();
    if (names.isEmpty() && m_shells.openNames().isEmpty()) { proceed(); return; }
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
    askBeforeStopping(QStringLiteral("app_quit"), [this, proceed = std::move(proceed)]() mutable {
        if (directTerminal()) stopAllRuns(QStringLiteral("app_quit"), std::move(proceed));
        else proceed();
    }, std::move(cancelled), directTerminal()); // without the direct terminal quitting stops no agent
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
    // Restarting ends the open terminals: asked, unless the owner agreed to it already with the update.
    const auto restart = [this] {
        m_endingConfirmed = true;
        if (m_updatedTo.isEmpty() || m_relaunching) return;
        requestRelaunch(m_updatedTo);
        Q_EMIT updateChanged();
    };
    if (m_endingConfirmed) restart();
    else askBeforeStopping(QStringLiteral("update"), restart, {}, false);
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
    // The terminals of this app end with the restart that follows, with any Core.
    askBeforeStopping(QStringLiteral("update"), [this, direct = directTerminal()] { m_endingConfirmed = true; install(direct); }, {}, directTerminal());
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
        m_endingConfirmed = false;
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

void AppController::readFile(const QString &session, const QString &path)
{
    const auto s = m_agents.find(session);
    if (s && !path.isEmpty()) emit readRequested(path, s->host == QLatin1String("local") ? QString() : s->host);
}

QVariantList AppController::liveAgents() const
{
    QVariantList out;
    for (const Session &s : m_agents.all())
        if (s.state != SessionState::Done && s.state != SessionState::Failed)
            out << QVariantMap{{"id", s.id}, {"name", s.name.simplified()}};
    return out;
}
