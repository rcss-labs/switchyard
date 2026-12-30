// The QML-facing facade over Core: holds the models, applies events, and exposes
// every API call the screens need through `call()`.
#pragma once

#include "viewstate.h"
#include <QDir>
#include <QJSValue>
#include <QObject>
#include <QProcess>
#include <QSet>
#include <QTimer>
#include <QUuid>
#include <QVariantMap>
#include <memory>

#include "themeapplier.h"
#include "client/coreclient.h"
#include "client/links.h"
#include "models/attachments.h"
#include "models/progress.h"
#include "models/circles.h"
#include "models/collisions.h"
#include "models/limits.h"
#include "models/engineswitch.h"
#include "models/logreader.h"
#include "models/plan.h"
#include "models/boards.h"
#include "models/timeline.h"
#include "models/tunnels.h"
#include "models/routines.h"
#include "models/servers.h"
#include "models/telemetry.h"
#include "models/tell.h"
#include "models/copies.h"
#include "models/instruments.h"
#include "models/teach.h"
#include "models/ticketcheck.h"
#include "models/inboxreader.h"
#include "models/connectorscontroller.h"
#include "models/calendar.h"
#include "models/questionscontroller.h"
#include "models/questionspage.h"
#include "models/workerscontroller.h"
#include "models/insightcontrollers.h"
#include "models/listmodels.h"
#include "models/suggest.h"
#include "models/itemactions.h"
#include "models/templates.h"
#include "models/startplan.h"
#include "models/plainterminals.h"
#include "models/pulls.h"
#include "models/search.h"

class QQuickTextDocument;

class AppController : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString connectionState READ connectionState NOTIFY connectionStateChanged)
    Q_PROPERTY(bool directTerminal READ directTerminal NOTIFY connectionStateChanged)
    /// Connected to a Core that cannot run agents in this app's terminals (no `direct_terminal`): the app says to update.
    Q_PROPERTY(bool coreTooOld READ coreTooOld NOTIFY connectionStateChanged)
    Q_PROPERTY(QString connectionError READ connectionError NOTIFY connectionStateChanged)
    Q_PROPERTY(QString socketPath READ socketPath CONSTANT)
    Q_PROPERTY(QString coreVersion READ coreVersion NOTIFY connectionStateChanged)
    Q_PROPERTY(sy::AgentListModel *agents READ agents CONSTANT)
    /// "state", "project" or "computer"; kept in the view state.
    Q_PROPERTY(QString groupBy READ groupBy WRITE setGroupBy NOTIFY viewChanged)
    /// Core keeps pins and project colours; false for an older one, which offers neither.
    Q_PROPERTY(bool projectsSupported READ projectsSupported NOTIFY configChanged)
    Q_PROPERTY(sy::ListFilterModel *inbox READ inbox CONSTANT)
    Q_PROPERTY(sy::HostModel *hosts READ hosts CONSTANT)
    Q_PROPERTY(int waitingCount READ waitingCount NOTIFY countsChanged)
    Q_PROPERTY(sy::InboxReader *reader READ reader CONSTANT)
    Q_PROPERTY(sy::ItemActions *itemActions READ itemActions CONSTANT)
    Q_PROPERTY(sy::TemplatesController *templates READ templates CONSTANT)
    Q_PROPERTY(sy::StartPlan *startPlan READ startPlan CONSTANT)
    Q_PROPERTY(sy::PullsController *pulls READ pulls CONSTANT)
    Q_PROPERTY(sy::SearchController *search READ search CONSTANT)
    Q_PROPERTY(int inboxUnseen READ inboxUnseen NOTIFY countsChanged)
    Q_PROPERTY(int agentCount READ agentCount NOTIFY countsChanged)
    Q_PROPERTY(QString selectedAgentId READ selectedAgentId NOTIFY selectedAgentChanged)
    Q_PROPERTY(QVariantMap selectedAgent READ selectedAgent NOTIFY selectedAgentChanged)
    /// The panel open over the terminal of the agent on screen, or "". Not saved: every agent starts at its terminal.
    Q_PROPERTY(QString panel READ panel NOTIFY panelChanged)
    Q_PROPERTY(QVariantMap settings READ settings NOTIFY settingsChanged)
    Q_PROPERTY(QVariantList repos READ repos NOTIFY configChanged)
    Q_PROPERTY(QVariantList credentials READ credentials NOTIFY configChanged)
    Q_PROPERTY(QStringList hostNames READ hostNames NOTIFY configChanged)
    /// Said on the pages about this computer when there is another host, and on the Machine page while an agent runs
    /// on one. Empty otherwise.
    Q_PROPERTY(QString thisComputerNote READ thisComputerNote NOTIFY configChanged)
    Q_PROPERTY(QString notMeasuredNote READ notMeasuredNote NOTIFY countsChanged)
    Q_PROPERTY(QVariantMap loadErrors READ loadErrors NOTIFY loadErrorsChanged)
    Q_PROPERTY(QVariantMap usageToday READ usageToday NOTIFY configChanged)
    Q_PROPERTY(int hostCount READ hostCount NOTIFY configChanged)
    // The connector cards, their form, the JQL test and the Inbox rows.
    Q_PROPERTY(sy::ConnectorsController *connectors READ connectors CONSTANT)
    /// Jira boards (docs/api.md, "Jira boards").
    Q_PROPERTY(sy::BoardsController *boards READ boards CONSTANT)
    // Calendar and held notifications
    Q_PROPERTY(sy::Calendar *calendar READ calendar CONSTANT)
    Q_PROPERTY(sy::Hold *hold READ hold CONSTANT)
    Q_PROPERTY(QVariantMap groupCounts READ groupCounts NOTIFY countsChanged)
    // False when Core has no sessions.remove (an older Core): every "Remove from list" control is hidden.
    Q_PROPERTY(bool removeSupported READ removeSupported NOTIFY configChanged)
    // Usage history, machine load, the AI tools' files (docs/api.md). Each loads when its screen is shown.
    Q_PROPERTY(sy::UsageController *usageHistory READ usageHistory CONSTANT)
    Q_PROPERTY(sy::MachineController *machine READ machine CONSTANT)
    Q_PROPERTY(sy::WorkersController *workers READ workers CONSTANT)
    Q_PROPERTY(sy::QuestionsController *question READ question CONSTANT)
    Q_PROPERTY(sy::QuestionsPage *questions READ questions CONSTANT)
    Q_PROPERTY(sy::ToolFilesController *toolFiles READ toolFiles CONSTANT)
    // The repository suggested for a new agent (workspace.suggest).
    Q_PROPERTY(sy::WorkspaceSuggestController *suggest READ suggest CONSTANT)
    /// The terminals without an AI (not agents: Core does not know them).
    Q_PROPERTY(sy::PlainTerminals *shells READ shells CONSTANT)
    // What extensions.list could not read, in plain words (extensions.warnings); empty when everything was read.
    Q_PROPERTY(QStringList extensionWarnings READ extensionWarnings NOTIFY extensionsChanged)
    // "system", "light" or "dark": kept in the view state and applied at once.
    // False while the main window is hidden or minimised: screens that poll Core stop.
    Q_PROPERTY(bool windowShown READ windowShown NOTIFY windowShownChanged)
    Q_PROPERTY(QString theme READ theme WRITE setTheme NOTIFY themeChanged)
    Q_PROPERTY(QString themeError READ themeError NOTIFY themeChanged)
    Q_PROPERTY(bool coreStarting READ coreStarting NOTIFY coreStartChanged)
    Q_PROPERTY(QString coreStartError READ coreStartError NOTIFY coreStartChanged)
    // Restored view (see ViewState). Without a ViewState these still work, they just are not saved.
    Q_PROPERTY(QString section READ section WRITE setSection NOTIFY viewChanged)
    Q_PROPERTY(QString settingsSection READ settingsSection WRITE setSettingsSection NOTIFY viewChanged)
    Q_PROPERTY(bool toolsOpen READ toolsOpen WRITE setToolsOpen NOTIFY viewChanged)
    Q_PROPERTY(int sidebarWidth READ sidebarWidth WRITE setSidebarWidth NOTIFY viewChanged)
    Q_PROPERTY(QVariantMap inboxFilter READ inboxFilter NOTIFY viewChanged)
    Q_PROPERTY(QString agentSearch READ agentSearch NOTIFY viewChanged)
    Q_PROPERTY(QVariantMap skillFilters READ skillFilters WRITE setSkillFilters NOTIFY viewChanged)
    // Skills and plugins: JSON objects shaped like proto::Extension, Marketplace.
    Q_PROPERTY(QVariantList extensions READ extensions NOTIFY extensionsChanged)
    Q_PROPERTY(QVariantList marketplaces READ marketplaces NOTIFY extensionsChanged)
    // False until the first answer of extensions.list: Core starts the claude and codex programs for it, which can take long.
    Q_PROPERTY(bool extensionsLoaded READ extensionsLoaded NOTIFY extensionsChanged)
    Q_PROPERTY(bool extensionsSupported READ extensionsSupported NOTIFY extensionsChanged)
    // Where `claude` and `codex` are (agents.programs): [{agent, source, path, problem}]. State: idle, loading, ready,
    // unsupported (an older Core without the method: show no status line) or error.
    Q_PROPERTY(QVariantList programs READ programs NOTIFY programsChanged)
    Q_PROPERTY(QString programsState READ programsState NOTIFY programsChanged)
    // The kinds of agent (agents.kinds, models/agentkinds.h), in the order to offer them: {wire, name, program,
    // abilities}. `kindByWire` has the same by word. `kindsSupported`: the Core knows more than the two built in.
    Q_PROPERTY(QVariantList agentKinds READ agentKinds NOTIFY agentKindsChanged)
    Q_PROPERTY(QVariantMap kindByWire READ kindByWire NOTIFY agentKindsChanged)
    Q_PROPERTY(bool kindsSupported READ kindsSupported NOTIFY agentKindsChanged)
    /// Said once, when the first OpenCode agent is there.
    Q_PROPERTY(bool openCodeNotice READ openCodeNotice NOTIFY openCodeNoticeChanged)
    // Updates (docs/api.md "Updates"). All of this stays hidden when Core has no updates.* methods.
    Q_PROPERTY(bool updateSupported READ updateSupported NOTIFY updateChanged)
    Q_PROPERTY(QVariantMap updateInfo READ updateInfo NOTIFY updateChanged)
    Q_PROPERTY(bool updateBannerVisible READ updateBannerVisible NOTIFY updateChanged)
    Q_PROPERTY(QString updatedTo READ updatedTo NOTIFY updateChanged)
    Q_PROPERTY(bool restarting READ restarting NOTIFY updateChanged)
    Q_PROPERTY(QString appVersion READ appVersion NOTIFY updateChanged)

public:
    explicit AppController(QObject *parent = nullptr);
    ~AppController() override;

    /// Not owned. Without one the Theme setting is only remembered.
    void setThemeApplier(ThemeApplier *applier);
    bool windowShown() const { return m_windowShown; }
    void setWindowShown(bool shown) { if (shown != m_windowShown) { m_windowShown = shown; Q_EMIT windowShownChanged(); } }
    QString theme() const { return m_theme; }
    void setTheme(const QString &theme);
    QString themeError() const { return m_themeError; }
    sy::UsageController *usageHistory() { return &m_usageHistory; }
    sy::MachineController *machine() { return &m_machine; }
    sy::WorkersController *workers() { return &m_workers; }
    sy::QuestionsController *question() { return &m_questions; }
    sy::QuestionsPage *questions() { return &m_questionsPage; }
    sy::WorkersController m_workers;
    sy::ConnectorsController m_connectorCards;
    sy::BoardsController m_boards;
    QString m_ticketAgents; ///< the agents of Jira tickets with their states, as the boards were last told
    sy::Hold m_hold;
    sy::Calendar m_calendar; // after m_hold, which it reads
    sy::QuestionsController m_questions;
    sy::QuestionsPage m_questionsPage;
    QVariantMap aboutAgent(const sy::Session &session) const;
    sy::ToolFilesController *toolFiles() { return &m_toolFiles; }
    sy::WorkspaceSuggestController *suggest() { return &m_suggest; }
    sy::PlainTerminals *shells() { return &m_shells; }
    QStringList extensionWarnings() const { return m_extensionWarnings; }
    /// Not owned. Replaces the system calls that open links and folders (tests).
    void setLinkOpener(sy::LinkOpener *opener) { m_opener = opener ? opener : m_systemOpener.get(); }
    sy::CoreClient *client() { return &m_client; }
    /// Command used by startCore(); defaults to `systemctl --user start switchyard-core.service`.
    void setCoreStartCommand(const QStringList &argv) { m_coreStartCommand = argv; }
    void connectToCore(const QString &socketPath = {});
    /// Not owned. Call before connectToCore so the saved view is applied once the agents are known.
    void setViewState(ViewState *state);
    ViewState *viewState() const { return m_view; }
    QString section() const { return m_section; }
    void setSection(const QString &section);
    QString settingsSection() const { return m_settingsSection; }
    void setSettingsSection(const QString &section);
    int sidebarWidth() const { return m_sidebarWidth; }
    void setSidebarWidth(int width);
    bool toolsOpen() const { return m_toolsOpen; }
    void setToolsOpen(bool open);
    QVariantMap inboxFilter() const { return m_inboxFilterState; }
    QString agentSearch() const { return m_agentSearch; }
    QVariantMap skillFilters() const { return m_skillFilters; }
    void setSkillFilters(const QVariantMap &filters);
    QVariantList extensions() const { return m_extensions; }
    QVariantList marketplaces() const { return m_marketplaces; }
    bool extensionsLoaded() const { return m_extensionsLoaded; }
    bool extensionsSupported() const { return m_extensionsSupported; }
    QVariantList programs() const { return m_programs; }
    QString programsState() const { return m_programsState; }
    QVariantList agentKinds() const;
    QVariantMap kindByWire() const;
    bool kindsSupported() const { return m_client.hasCapability(QStringLiteral("agent_opencode")); }
    bool openCodeNotice() const { return m_openCodeNotice; }
    Q_INVOKABLE void dismissOpenCodeNotice();

    bool updateSupported() const { return m_updateSupported; }
    QVariantMap updateInfo() const;
    bool updateBannerVisible() const;
    /// Set when Core is newer than this app and the app was not restarted by itself: "Switchyard was updated to X".
    QString updatedTo() const { return m_updatedTo; }
    /// Core went away while it was installing an update: say so instead of showing the disconnected page.
    bool restarting() const { return m_restarting; }
    QString appVersion() const { return m_appVersion; }
    void setAppVersion(const QString &version);
    QString executablePath() const { return m_executablePath; }
    /// The installed executable, fixed at startup: after an update Linux reports the replaced file as "... (deleted)".
    void setExecutablePath(const QString &path) { m_executablePath = installedExecutablePath(path); }
    static QString installedExecutablePath(const QString &path);
    /// How long "restarting" is shown after the connection drops during an install (about 90 s).
    void setRestartingGrace(int ms) { m_restartingGraceMs = ms; }
    /// The relaunch could not start: fall back to the "updated" banner.
    void relaunchFailed();
    /// Runs `proceed` at once when no global file has unsaved edits; else asks the owner first (the screen shows the
    /// question) and runs `proceed` only after they saved or gave the edits up, or `cancelled` when they stay.
    /// Every way out of the app goes through here, so an edit is never lost by quitting.
    void requestLeave(std::function<void()> proceed, std::function<void()> cancelled = {});

    // ---- direct terminal (docs/api.md "Direct terminal"); all of it is off for a Core without the capability ----
    /// Core runs agents in terminals of the clients, and asks this app for them (`terminal_wanted`).
    bool coreTooOld() const { return connectionState() == QLatin1String("connected") && !directTerminal(); }
    bool directTerminal() const { return m_client.hasCapability(QStringLiteral("direct_terminal")); }
    /// The id this app gives `terminals.register`; yard run is told it with `--client-id`.
    QString clientId() const { return m_clientId; }
    /// Names of the agents that are working now (preparing or running): the ones quitting stops in the middle of a turn.
    QStringList workingAgentNames() const;
    /// Quitting: with the capability, asks first when agents are working (`quitAsked`, answered by confirmQuit() or
    /// cancelQuit()), then stops every run (`runs.stop_all`, waiting at most kQuitWaitMs) and calls `proceed`. Without
    /// the capability `proceed` runs at once, as it always did. `cancelled` runs when the owner chose Cancel.
    void askQuit(std::function<void()> proceed, std::function<void()> cancelled = {});
    /// Stops every run, no question (the update restart, after the owner was asked when installing).
    /// Asks Core to stop every run and calls `then` when it answered or after `limitMs` (default: kQuitWaitMs), once.
    void stopAllRuns(const QString &reason, std::function<void()> then, int limitMs = -1);
    Q_INVOKABLE void confirmQuit();
    Q_INVOKABLE void cancelQuit();
    void setQuitWaitMs(int ms) { m_quitWaitMs = ms; }
    static constexpr int kQuitWaitMs = 10000;
    /// `sessions.continue`: restart an interrupted agent with its conversation.
    Q_INVOKABLE void continueAgent(const QString &id, const QJSValue &callback = {});
    /// `text` that Qt Quick shows as it is even in a control that has no text-format setting (tooltips, messages): text
    /// from outside that begins like markup (`<b>`, `&lt;`) would otherwise be drawn as rich text. Adds invisible characters.
    Q_INVOKABLE static QString plainText(const QString &text);
    /// The paragraphs of a text in this document read left to right, whatever their first letter (Qt lays a line out from
    /// its first strong letter otherwise). Called again after each change of the text.
    Q_INVOKABLE void leftToRight(QQuickTextDocument *document);
    /// A question about leaving or stopping agents is open now; a further request to leave is dropped while it is.
    bool asking() const { return m_leaveProceed || m_quitProceed; }
    Q_INVOKABLE void confirmLeave(); ///< the owner answered the question: go ahead
    Q_INVOKABLE void cancelLeave();  ///< the owner chose to stay

    QString connectionState() const;
    QString connectionError() const { return m_client.lastError(); }
    QString socketPath() const { return m_client.socketPath(); }
    QString coreVersion() const { return m_client.coreVersion(); }
    sy::AgentListModel *agents() { return &m_agentsFiltered; }
    QString groupBy() const { return m_agentsFiltered.groupBy(); }
    void setGroupBy(const QString &groupBy);
    bool projectsSupported() const { return m_projectsSupported; }
    Q_INVOKABLE QString projectColor(const QString &repoPath) const { return m_agentsFiltered.colorOf(repoPath); }
    Q_INVOKABLE void setPinned(const QString &id, bool pinned);
    /// An empty colour removes it.
    /// False for a project whose agents run on another computer: it has no "What agents should know".
    Q_INVOKABLE bool isLocalProject(const QString &path) const;
    Q_INVOKABLE void setProjectColor(const QString &repoPath, const QString &color);
    sy::ListFilterModel *inbox() { return &m_inboxFiltered; }
    sy::HostModel *hosts() { return &m_hosts; }
    sy::AgentModel *agentModel() { return &m_agents; }
    sy::InboxModel *inboxModel() { return &m_inbox; }
    QString thisComputerNote() const;
    QString notMeasuredNote() const;
    int waitingCount() const { return m_agents.waitingCount(); }
    int finishedTurnCount() const { return m_agents.finishedTurnCount(); }
    sy::InboxReader *reader() { return &m_reader; }
    sy::ItemActions *itemActions() { return &m_itemActions; }
    sy::TemplatesController *templates() { return &m_templates; }
    sy::StartPlan *startPlan() { return &m_startPlan; }
    sy::PullsController *pulls() { return &m_pulls; }
    sy::SearchController *search() { return &m_search; }
    int inboxUnseen() const { return m_inbox.unseenCount(); }
    int agentCount() const { return m_agents.rowCount(); }
    QString selectedAgentId() const { return m_selected; }
    /// A page of the sections is in front: no agent and no terminal.
    bool pageShown() const { return m_selected.isEmpty() && m_shells.selected().isEmpty(); }
    QVariantMap selectedAgent() const;
    QString panel() const { return m_panel; }
    /// The icon of a panel: opens it, switches to it, or closes the one it opened.
    Q_INVOKABLE void togglePanel(const QString &name);
    Q_INVOKABLE void closePanel() { setPanel({}); }
    QVariantMap settings() const { return m_settings.toJson().toVariantMap(); }
    QVariantList repos() const;
    QVariantList credentials() const;
    QStringList hostNames() const;
    QVariantMap loadErrors() const { return m_loadErrors; }
    QVariantMap usageToday() const { return m_usage; }
    int hostCount() const { return m_hosts.rowCount(); }
    sy::ConnectorsController *connectors() { return &m_connectorCards; }
    sy::BoardsController *boards() { return &m_boards; }
    sy::Calendar *calendar() { return &m_calendar; }
    sy::Hold *hold() { return &m_hold; }
    /// "Waiting on me": where the summary of a hold leads.
    void showWaiting();
    bool removeSupported() const { return m_removeSupported; }
    QVariantMap groupCounts() const;
    bool coreStarting() const { return m_coreStarting; }
    QString coreStartError() const { return m_coreStartError; }

    /// Low-level call used by the typed helpers and the tests.
    void callRpc(const QString &method, QJsonObject params, std::function<void(const sy::RpcResult &)> done);

    // QML entry points. Callbacks are `function(ok, result, errorMessage)`.
    Q_INVOKABLE void call(const QString &method, const QVariantMap &params, const QJSValue &callback = {});
    Q_INVOKABLE void selectAgent(const QString &id);
    /// The agent whose page is to open the engine menu ("Continue with another engine" of its sidebar row); taken once read.
    Q_PROPERTY(QString engineAskId READ engineAskId NOTIFY engineAskChanged)
    QString engineAskId() const { return m_engineAskId; }
    Q_INVOKABLE void askEngine(const QString &id);
    Q_INVOKABLE void engineAskTaken();
    // The jump field (Ctrl+Shift+K). `pages` are the settings pages, {id, label}.
    Q_INVOKABLE QVariantList jump(const QString &query, const QVariantList &pages) const;
    /// `entry` is the id of the jump field's "Answer Yes": the agent and the question it showed.
    Q_INVOKABLE void answerYes(const QString &entry);
    /// An answer from a notification: a failure is said by another one, also while the agent is on screen.
    void answerFromNotice(const QString &id, const QJsonObject &answer);
    std::optional<sy::Session> session(const QString &id) const { return m_agents.find(id); }
    Q_INVOKABLE void requestJump() { Q_EMIT jumpRequested(); }
    /// The field closed; `restore` when nothing was chosen, and the keyboard goes back where it was.
    Q_INVOKABLE void jumpClosed(bool restore) { Q_EMIT jumpFinished(restore); }
    /// True for a done or failed agent when Core can remove agents from the list.
    Q_INVOKABLE bool canRemove(const QString &id) const;
    /// The agents of the Done group as the sidebar shows them (the search applies), in the order shown.
    Q_INVOKABLE QStringList finishedAgentIds() const;
    /// {title, message, button} of the one question asked before removing: plain text, files stay, where the folder is.
    Q_INVOKABLE QVariantMap removalPrompt(const QStringList &ids) const;
    /// Takes finished agents off the list (sessions.remove). Their files are never deleted. The callback gets
    /// `function(ok, removedIds, message)`; `message` also lists what Core kept and why. The next agent is selected.
    Q_INVOKABLE void removeAgents(const QStringList &ids, const QJSValue &callback = {});
    Q_INVOKABLE void openAgent(const QString &id, const QString &panel);
    Q_INVOKABLE void showInbox();
    Q_INVOKABLE void createAgent(const QVariantMap &request, const QJSValue &callback = {});
    Q_INVOKABLE void refreshAll();
    Q_INVOKABLE void refreshConnectors() { m_connectorCards.refresh(); }
    /// The card of a connector: on Sources, or on Credentials for 1Password.
    Q_INVOKABLE void showConnector(const QString &service);
    /// settings.save of what the owner changed only, on top of freshly read settings, so that a site or email that a
    /// connect saved meanwhile does not come back. `callback(ok, message)`.
    Q_INVOKABLE void saveSettings(const QVariantMap &patch, const QJSValue &callback);
    /// A page's unsaved `draft`, made from `old`, moved onto `newer`.
    Q_INVOKABLE QVariantMap rebasedSettings(const QVariantMap &draft, const QVariantMap &old, const QVariantMap &newer) const;
    Q_INVOKABLE void refreshInbox(const QJSValue &callback = {});
    Q_INVOKABLE void startCore();
    Q_INVOKABLE void installUpdate();
    Q_INVOKABLE void checkForUpdates();
    /// "Later": hide the banner until the app restarts or a newer version is offered.
    Q_INVOKABLE void dismissUpdate();
    /// "Restart Switchyard" after Core was updated.
    Q_INVOKABLE void restartSwitchyard();
    Q_INVOKABLE void refreshExtensions();
    Q_INVOKABLE void refreshPrograms();
    /// "Open in Jira" and so on for a link that came from outside, or "" when it must not be offered (see sy::linkToOpen).
    Q_INVOKABLE QString linkLabel(const QString &sourceKind, const QString &url) const;
    /// Opens a web address from outside (ticket, pull request, message) if it is allowed. False when it is not.
    Q_INVOKABLE bool openWebLink(const QString &url);
    /// Opens the agent's folder in VS Code, else the file manager, if the button is enabled for it.
    Q_INVOKABLE bool openFolder(const QString &agentId);
    /// Opens http, https and mailto links only. Anything else from third-party text is refused.
    Q_INVOKABLE bool openLink(const QString &url) const;
    /// A file an agent worked on, in the owner's editor; `editor` is empty when there is none.
    Q_INVOKABLE QString editor() const;
    /// A file chosen in a dialog, as a path.
    Q_INVOKABLE QString localPath(const QUrl &url) const { return url.toLocalFile(); }
    /// The agents a ticket's attachment can be given to, the ticket's own first: [{id, name}].
    Q_INVOKABLE QVariantList bundleReceivers(const QString &itemId) const;
    Q_INVOKABLE bool openAgentFile(const QString &agentId, const QString &path);
    /// Third-party Markdown with remote images and HTML removed, safe for a Text item.
    Q_INVOKABLE QString safeMarkdown(const QString &markdown) const;
    Q_INVOKABLE QVariantMap inboxItem(const QString &id) const;
    Q_INVOKABLE void setInboxFilter(const QString &source, bool unseenOnly, bool showDismissed);
    /// The item the Inbox has chosen. The list does not lose it by itself: not when reading it makes it seen under
    /// "Unseen only", and not when it is dismissed elsewhere while a comment on it is half written.
    Q_INVOKABLE void holdInboxItem(const QString &id);
    /// The owner puts these away: they may leave the list.
    /// What leaving now would lose besides the global files, in words; empty when nothing.
    Q_INVOKABLE QString unsavedWork() const;
    /// Settings says which of its categories or forms hold changes that are not stored: quitting asks about them.
    Q_INVOKABLE void setUnsavedSettings(const QString &what, bool unsaved) { if (unsaved) m_unsavedSettings.insert(what); else m_unsavedSettings.remove(what); }
    Q_PROPERTY(sy::ProgressController *progress READ progress CONSTANT)
    sy::ProgressController *progress() { return &m_progress; }
    Q_PROPERTY(sy::CirclesController *circles READ circles CONSTANT)
    sy::CirclesController *circles() { return &m_circles; }
    Q_PROPERTY(sy::CollisionsController *collisions READ collisions CONSTANT)
    sy::CollisionsController *collisions() { return &m_collisions; }
    Q_PROPERTY(sy::LimitsController *limits READ limits CONSTANT)
    sy::LimitsController *limits() { return &m_limits; }
    Q_PROPERTY(sy::EngineSwitchController *engineSwitch READ engineSwitch CONSTANT)
    sy::EngineSwitchController *engineSwitch() { return &m_engineSwitch; }
    /// The line about the engine's provider is shown once for each engine.
    Q_INVOKABLE bool engineNoticeSeen(const QString &engine) const;
    Q_INVOKABLE void setEngineNoticeSeen(const QString &engine);
    Q_PROPERTY(sy::PlanController *plan READ plan CONSTANT)
    sy::PlanController *plan() { return &m_plan; }
    // 0.1.19
    Q_PROPERTY(sy::TimelineController *timeline READ timeline CONSTANT)
    Q_PROPERTY(sy::TunnelsController *tunnels READ tunnels CONSTANT)
    Q_PROPERTY(sy::LogReaderController *logReader READ logReader CONSTANT)
    sy::TimelineController *timeline() { return &m_timeline; }
    sy::TunnelsController *tunnels() { return &m_tunnels; }
    sy::LogReaderController *logReader() { return &m_logReader; }
    /// [{id, name}] of the agents that run: what can be typed into.
    Q_INVOKABLE QVariantList liveAgents() const;
    /// "Read": a file of this agent's folder, on the agent's computer, in the log reader.
    Q_INVOKABLE void readFile(const QString &session, const QString &path);
    Q_PROPERTY(sy::TellController *tell READ tell CONSTANT)
    sy::TellController *tell() { return &m_tell; }
    Q_PROPERTY(sy::AttachmentsController *attachments READ attachments CONSTANT)
    sy::AttachmentsController *attachments() { return &m_attachments; }
    Q_PROPERTY(sy::CopiesController *copies READ copies CONSTANT)
    sy::CopiesController *copies() { return &m_copies; }
    // Instruments on agents (models/instruments.h).
    Q_PROPERTY(sy::BranchesController *branches READ branches CONSTANT)
    Q_PROPERTY(sy::RunningController *running READ running CONSTANT)
    Q_PROPERTY(sy::FilesController *files READ files CONSTANT)
    Q_PROPERTY(sy::ToolboxController *toolbox READ toolbox CONSTANT)
    Q_PROPERTY(sy::AccountController *account READ account CONSTANT)
    Q_PROPERTY(sy::BundlesController *bundles READ bundles CONSTANT)
    Q_PROPERTY(sy::ServersController *servers READ servers CONSTANT)
    /// Settings, Connections, and the page Routines.
    Q_PROPERTY(sy::ServersController *connections READ connections CONSTANT)
    Q_PROPERTY(sy::RoutinesController *routines READ routines CONSTANT)
    Q_PROPERTY(sy::TelemetryController *telemetry READ telemetry CONSTANT)
    sy::BranchesController *branches() { return &m_branches; }
    sy::RunningController *running() { return &m_running; }
    sy::FilesController *files() { return &m_files; }
    sy::ToolboxController *toolbox() { return &m_toolbox; }
    sy::AccountController *account() { return &m_account; }
    sy::BundlesController *bundles() { return &m_bundles; }
    sy::ServersController *servers() { return &m_servers; }
    sy::ServersController *connections() { return &m_connections; }
    sy::RoutinesController *routines() { return &m_routines; }
    /// The page Routines at the routine of this name: where the notice of a proposal leads.
    void showRoutine(const QString &name);
    sy::TelemetryController *telemetry() { return &m_telemetry; }
    Q_PROPERTY(sy::TeachController *teach READ teach CONSTANT)
    sy::TeachController *teach() { return &m_teach; }
    Q_PROPERTY(sy::TicketCheckController *ticketCheck READ ticketCheck CONSTANT)
    sy::TicketCheckController *ticketCheck() { return &m_ticketCheck; }
    Q_INVOKABLE void putAway(const QStringList &ids) { m_putAway.unite(QSet<QString>(ids.begin(), ids.end())); }
    Q_INVOKABLE void setAgentSearch(const QString &text);
    Q_INVOKABLE QString formatTime(const QVariant &time) const;
    Q_INVOKABLE QString formatTokens(double count) const;

Q_SIGNALS:
    void readRequested(const QString &path, const QString &host);
    void connectionStateChanged();
    void countsChanged();
    void selectedAgentChanged();
    /// The agent was asked for at its terminal (`openAgent`).
    void terminalAsked(const QString &id);
    void panelChanged();
    void engineAskChanged();
    void settingsChanged();
    void configChanged();
    void loadErrorsChanged();
    void coreStartChanged();
    void viewChanged();
    void extensionsChanged();
    void updateChanged();
    void programsChanged();
    void agentKindsChanged();
    void openCodeNoticeChanged();
    void themeChanged();
    void windowShownChanged();
    /// The app should start the installed executable again and quit (Core is newer). Emitted once per version.
    void relaunchRequested(const QString &version);
    /// The app is about to close with unsaved edits: the screen asks, then calls confirmLeave() or cancelLeave().
    void leaveAsked();
    /// Agents are working and the owner is about to stop them (`reason` is "app_quit" or "update"): ask, then call
    /// confirmQuit() or cancelQuit().
    void quitAsked(const QStringList &agentNames, const QString &reason);
    /// Core asks this app for a terminal for the session (`terminal_wanted`); make one, shown or not.
    void terminalWanted(const QString &sessionId);
    /// A native notification should be shown.
    void notify(const QString &kind, const QString &title, const QString &body, const QString &sessionId, const QString &connector = {}, const QString &questionId = {});
    void agentRemoved(const QString &id);
    void jumpRequested();
    void jumpFinished(bool restore);
    /// Something went wrong that the user should see, outside any one screen.
    void errorMessage(const QString &text);

private:
    /// selectAgent with the panel the agent is opened on.
    void select(const QString &id, const QString &panel);
    void setPanel(const QString &name);
    void onReady();
    void restoreView();
    void refreshUpdate();
    void refreshExtensionWarnings();
    void applyUpdate(const sy::UpdateStatus &status);
    void evaluateVersions();
    void setRestarting(bool on);
    void requestRelaunch(const QString &version);
    QString relaunchedFor() const;
    void onEvent(const sy::Event &event);
    void load(const char *method, const QString &area, QJsonObject params, std::function<void(const QJsonValue &)> apply);
    void applyResult(const QString &method, const QJsonObject &params, const QJsonValue &result, bool select = true);
    void emitCounts();
    void dropAgent(const QString &id);
    void probeRemoveSupport();
    QVariantMap agentMap(const sy::Session &session) const;
    void loadSettings();
    void applySettings(const QJsonObject &stored);
    void setLoadError(const QString &area, const QString &message);
    static QJsonObject objectFromVariant(const QVariantMap &map);

    QString jiraBase() const { return m_settings.jiraBaseUrl; }
    sy::FolderAction folderActionFor(const sy::Session &session) const;
    std::unique_ptr<sy::LinkOpener> m_systemOpener;
    sy::LinkOpener *m_opener = nullptr;
    sy::CoreClient m_client;
    sy::AgentModel m_agents;
    sy::InboxModel m_inbox;
    sy::HostModel m_hosts;
    sy::AgentListModel m_agentsFiltered{&m_agents};
    sy::ListFilterModel m_inboxFiltered;
    bool m_projectsSupported = false;
    QStringList m_recent; // agents looked at, the latest last
    QSet<QString> m_fromNotice, m_putAway;
    QString m_heldItem;
    void loadProjects();
    void applyProjects(const QJsonValue &list);
    sy::UsageController m_usageHistory;
    sy::MachineController m_machine;
    sy::ToolFilesController m_toolFiles;
    sy::WorkspaceSuggestController m_suggest;
    sy::PlainTerminals m_shells{QDir::homePath()};
    sy::InboxReader m_reader;
    sy::ItemActions m_itemActions;
    sy::TicketCheckController m_ticketCheck; // after the reader it follows
    sy::TemplatesController m_templates;
    sy::StartPlan m_startPlan;
    sy::ProgressController m_progress;
    sy::CopiesController m_copies;
    sy::TeachController m_teach;
    sy::AttachmentsController m_attachments;
    sy::CirclesController m_circles;
    sy::TellController m_tell;
    sy::CollisionsController m_collisions;
    sy::LimitsController m_limits;
    sy::EngineSwitchController m_engineSwitch;
    QSet<QString> m_engineNoticesSeen; ///< also where there is no view state
    sy::PlanController m_plan;
    sy::TimelineController m_timeline;
    sy::TunnelsController m_tunnels;
    sy::LogReaderController m_logReader;
    sy::PullsController m_pulls;
    sy::SearchController m_search;
    sy::BranchesController m_branches;
    sy::RunningController m_running;
    sy::FilesController m_files;
    sy::ToolboxController m_toolbox;
    sy::AccountController m_account;
    sy::BundlesController m_bundles;
    sy::ServersController m_servers;
    sy::ServersController m_connections;
    sy::RoutinesController m_routines;
    sy::TelemetryController m_telemetry;
    std::function<void()> m_leaveProceed, m_leaveCancelled;
    QSet<QString> m_unsavedSettings;
    QString m_clientId = QUuid::createUuid().toString(QUuid::WithoutBraces);
    std::function<void()> m_quitProceed, m_quitCancelled;
    QString m_quitReason;
    int m_quitWaitMs = kQuitWaitMs;
    void registerTerminalHost();
    void leaveForPage();
    bool m_endingConfirmed = false; ///< the owner agreed to the end of the open terminals with an update
    void askBeforeStopping(const QString &reason, std::function<void()> proceed, std::function<void()> cancelled, bool agents = true);
    void install(bool stopAgents);
    QStringList m_extensionWarnings;
    ThemeApplier *m_themeApplier = nullptr;
    bool m_windowShown = true;
    QString m_theme = QStringLiteral("system"), m_themeError;
    sy::Settings m_settings;
    QMap<QString, sy::RepoConfig> m_repos;
    QMap<QString, sy::CredentialBinding> m_credentials;
    QVariantMap m_usage, m_loadErrors;
    bool m_removeSupported = true;
    QSet<QString> m_removing; // being removed: never picked as the next agent to show
    QString m_selected, m_panel;
    QString m_engineAskId;
    ViewState *m_view = nullptr;
    bool m_restored = false;
    QString m_section = QStringLiteral("inbox"), m_settingsSection = QStringLiteral("general"), m_agentSearch;
    int m_sidebarWidth = 0;
    bool m_toolsOpen = false;
    QVariantMap m_inboxFilterState, m_skillFilters;
    QVariantList m_extensions, m_marketplaces;
    bool m_extensionsSupported = true;
    bool m_extensionsLoaded = false;
    QVariantList m_programs;
    QString m_programsState = QStringLiteral("idle");
    /// An answer that fails is asked for again after 5 s, at most three times (`attempt` counts them).
    void loadAgentKinds(int attempt = 0);
    void lookForOpenCode();
    bool m_openCodeNotice = false, m_openCodeNoticeDone = false;
    QStringList m_coreStartCommand{QStringLiteral("systemctl"), QStringLiteral("--user"), QStringLiteral("start"), QStringLiteral("switchyard-core.service")};
    sy::UpdateStatus m_update;
    bool m_updateSupported = false, m_installRequested = false, m_sawInstalling = false, m_installingWhileConnected = false;
    bool m_reconnectedAfterInstall = false, m_relaunching = false, m_restarting = false;
    QString m_updateLocalError, m_dismissedVersion, m_updatedTo, m_appVersion, m_executablePath, m_relaunchedForMemory;
    QTimer m_restartingTimer;
    int m_restartingGraceMs = 90000;
    std::unique_ptr<QProcess> m_coreProcess;
    bool m_coreStarting = false;
    QString m_coreStartError;
};
