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
    /// A pull request for s3, with a failed check, its log and a comment.
    void seedPulls();
    /// Three invented conversations: an old one, one in Hebrew, one with a command.
    void seedSearch();

    // pulls.* (docs/api.md "Pull requests"), by session.
    QMap<QString, QJsonObject> pulls;
    QMap<QString, QString> pullProblems, checkLogs;
    QList<QJsonObject> pullCalls, pullSends;
    int pullGets = 0;
    bool pullLosesAnswer = false;
    QJsonObject pullView(const QString &id) const;
    void pushPull(const QString &id);

    // search.* (docs/api.md "Search old work").
    struct Conversation {
        QString key, agent, title, project, folder, at, sessionId;
        bool gone = false, folderExists = true;
        QList<QPair<QString, QString>> messages; // kind, text
    };
    QList<Conversation> conversations;
    QList<QJsonObject> searches, conversationCalls, continues;
    bool searchDeferred = false, continueRefused = false, indexing = false;
    bool moreHits = false, conversationDeferred = false, pullGetDeferred = false;
    QString pullGetFails; // the reason `pulls.get` is refused with
    int rebuilds = 0;
    QJsonObject searchResults(const QJsonObject &params) const;


    QMap<QString, sy::Session> sessions;
    QMap<QString, sy::SourceItem> inbox;
    QMap<QString, sy::Host> hosts;
    QMap<QString, sy::CredentialBinding> credentials;
    QMap<QString, sy::RepoConfig> repos;
    QList<sy::Note> notes;
    sy::Settings settings;
    QMap<QString, QString> briefs, diffs;
    QList<sy::RuleFile> rules;
    /// Like Core offering a resume to a registered client: the session a client says is on screen gets `terminal_wanted`
    /// (once) when it is running or waiting on the owner. Tests turn it off to start terminals themselves.
    bool offerOnScreen = true;
    QSet<QString> offered;
    QStringList attachArgv{"sh", "-c", "echo fake agent; exec sleep 100000"};
    QStringList lastDismissMany; // the ids of the last inbox.dismiss_many
    QStringList inboxRefreshErrors;
    // inbox.open and inbox.digest. `openMethod` false is a Core from before them; `detailError` is a source that does
    // not answer. inbox.list sends only the type, the chips and the summary state of `SourceItem::detail`.
    bool openMethod = true;
    QString detailError;
    /// The invented layout of a demo item ("i1".."i3"), and an unfinished Slack one.
    static QJsonObject sampleDetail(const QString &id);
    static QJsonObject slackConversation(const QString &state, const QString &problem = {});
    /// An issue and two more Slack messages, beside the three items of seedDemo().
    void seedInboxSamples();
    /// Both Yumdrake logins connected, the source on, and one failed deploy ("y1") in the Inbox.
    void seedYumdrake();
    /// AWS (docs/api.md "AWS"): the capability, the connector in `state`, the profiles of Core's fixture and, when
    /// connected, the source on with one alarm ("a1") and one cost ("a2") in the Inbox.
    void seedAws(const QString &state = QStringLiteral("connected"));
    /// The profiles of the invented ~/.aws/config: name, account_id, region?, problem?, command?.
    QList<QJsonObject> awsFile;
    /// What aws.profiles answers: `on` and `same_as` follow the stored choices.
    QJsonObject awsProfiles() const;
    /// The reason and the command connectors.connect refuses AWS with; no reason: it connects.
    QPair<QString, QString> awsRefusal;
    QList<QJsonObject> awsConnects;

    // connectors.* (docs/api.md "Connectors"), with made-up names. What connect answers depends on words in what is sent:
    // a token with `bad` is refused, `offline` cannot be reached, `limited` lacks permissions; a site with `nosuch` does
    // not exist; a query with `===` is wrong. `connectorsMethod` false: no connectors.* at all. `connectMethod` false: an
    // older Core, with connectors.list (name and is_set) and set_token only.
    QMap<QString, QJsonObject> connectors;
    bool connectorsMethod = true, connectMethod = true;
    /// The server each saved Yumdrake token was given for: it is refused anywhere else.
    QMap<QString, QString> tokenSites;
    /// Puts connectors.connect back after a test replaced it.
    void reinstallConnect();
    static QJsonObject connectorEntry(const QString &name, const QString &state);
    /// Sets the entry and pushes connectors_changed.
    void setConnector(const QJsonObject &entry);
    void setConnector(const QString &name, const QString &state) { setConnector(connectorEntry(name, state)); }
    QMap<QString, QString> receivedTokens; // what Core would have stored; tests assert the app sent it once
    QStringList unpricedModels;
    // Skills and plugins (docs/api.md "Skills and plugins"). Plain JSON, shaped like proto::Extension etc.
    QList<QJsonObject> extensions, availablePlugins, marketplaces;
    QMap<QString, QString> extensionMarkdown;
    QMap<QString, QStringList> extensionFiles;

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
    QJsonObject lastCreate; // the params of the last sessions.create
    QList<QJsonObject> creates;
    QSet<QString> createFailures; // source item ids whose sessions.create is refused
    QString createRefusal = QStringLiteral("the branch is checked out somewhere else"); // what it says then
    bool createSilent = false;    // the agent is made and no answer comes
    QString actDetailError;       // the change is made, and the item cannot be read after it
    QString draftFailure, peopleFailure;
    // 0.1.12 (fake012.cpp). `seedCare` adds its capabilities; without it nothing of 0.1.12 is offered.
    void installCare();
    void seedCare();
    QMap<QString, QJsonObject> progressLists; // session id -> SessionProgress
    bool progressDeferred = false;
    // 0.1.13 (fake013.cpp). `seedWatch` adds its capabilities.
    void installWatch();
    void seedWatch();
    QJsonObject told(const QString &text) const; // the answer of sessions.tell
    QList<QJsonObject> tells;                    // params of sessions.tell
    std::optional<QPair<int, QString>> tellFailure;
    bool tellDeferred = false, triesDeferred = false;
    QMap<QString, QJsonArray> circleTries;
    void seedCollisions();
    void seedLimits();
    QJsonObject limits;               // limits.get
    QList<QJsonObject> typedAnswers;  // terminals.typed
    bool limitsDeferred = false;
    // Switching the engine (fakeswitch.cpp, docs/api.md "Switching the engine"). `seedSwitch` adds the capability.
    void installSwitch();
    void seedSwitch();
    QList<QJsonObject> switches;          // params of sessions.switch_engine
    QJsonArray switchOptions;             // sessions.switch_options
    QJsonArray switchGaps;                // gaps refused unless accept_gaps is sent; empty: none
    QMap<QString, QJsonObject> conversationPages; // agent word -> ConversationView of sessions.conversation
    int conversationLimit = 60;           // a larger page keeps its end
    QList<QJsonObject> conversationAsks;  // params of sessions.conversation
    QList<QJsonObject> onLimitAsks;       // params of sessions.on_limit
    // 0.1.19 (fake019.cpp). `seedX` reads Core's fixtures and adds the capability.
    void install019();
    void seedTimeline();
    void seedTunnels();
    void seedLogs();
    void tunnelsChanged();
    void logChanged(const QJsonObject &file);
    void logFilterChanged(const QString &id, const QJsonObject &filter);
    QJsonObject logLine(qint64 n) const;
    QJsonObject logLines(const QJsonObject &params) const;
    QJsonObject timeline, tunnels, logFile, logMatches;
    qint64 logTotal = 0;
    int logsOpened = 0, filtersAsked = 0;
    QMap<QString, QJsonObject> logsOpen; // id -> LogFile as opened
    bool timelineDeferred = false, logLinesDeferred = false, logGone = false, logGiveCut = false;
    std::optional<QPair<int, QString>> tunnelFailure;
    // 0.1.15 (fakeplan.cpp).
    void installPlan();
    void seedPlan(const QString &fixture); // a fixture of crates/core/tests/fixtures; adds the capability
    void planChanged();
    QJsonObject plan;
    QList<QJsonObject> planAsks, planEdits;
    std::optional<QPair<int, QString>> planAskFailure, planEditFailure;
    bool planDeferred = false;
    int planGetFailures = 0; // the next readings of the plan are refused
    int planSeenFailures = 0;
    bool quietFails = false; // sessions.circles_quiet, collisions.quiet
    QJsonArray collisions; // collisions.list
    bool collisionsDeferred = false;
    QMap<QString, QJsonObject> checks; // item id -> TicketCheck
    bool readyDeferred = false;
    QMap<QString, QJsonObject> teachViews; // project -> TeachView
    std::optional<QPair<int, QString>> teachFailure;
    bool teachDeferred = false;
    QList<QJsonObject> teachCalls;         // params of teach.add
    QList<QJsonObject> attachCalls;        // params of sessions.attach
    std::optional<QPair<int, QString>> attachFailure;
    bool attachDeferred = false;
    QJsonObject attached(const QStringList &paths) const; // the answer of sessions.attach
    /// Sets the session's progress and pushes session_changed.
    void report(const QString &session, const sy::RunProgress &progress);

    // The instruments on agents (fake015.cpp, docs/api.md "Instruments on agents"), answered from the fixtures of
    // crates/core/tests/fixtures. `seedInsight` adds the capabilities and gives the demo agents their figures.
    void installInsight();
    void seedInsight();
    QJsonObject branches, seenFiles, toolbox, running, account;
    QList<QJsonObject> bundles;
    QList<QJsonObject> fetches, fileAsks, toolboxAsks, pathRefreshes, stops, bundleAdds, accountAsks, previewAsks; // params
    std::optional<QPair<int, QString>> stopFailure, bundleFailure;
    bool stopDeferred = false, branchesDeferred = false, bundleDeferred = false;
    void pushBundle(const QString &session, const QJsonObject &bundle);

    // servers.* (fakeservers.cpp, docs/api.md "Servers"). `seedServers` adds the capability and the invented list of
    // one session. A try reports what `triedAs` says: nothing is ever connected to.
    void installServers();
    void seedServers(const QString &session = QStringLiteral("s3"));
    QMap<QString, QJsonObject> serverLists;                             // session id -> Servers
    QList<QJsonObject> serverSaves, serverTries, serverAccepts, serverRemovals, serverOpens; // params
    bool tryDeferred = false, serverSaveDeferred = false, serverAcceptDeferred = false;
    std::optional<QPair<int, QString>> serverSaveFailure, serverTryFailure, serverOpenFailure;
    QString serverSaveField; // `data.field` of the refusal of a save; empty: the refusal names none
    QStringList serverOpenArgv{"true"};
    void serversChanged(const QString &session);
    void setServer(const QString &session, const QString &id, const QJsonObject &changes); // a null value removes a field

    // routines.* (fakeroutines.cpp, docs/api.md "Routines"). `seedRoutines` adds the capabilities, the saved
    // connections (the list of the owner "saved" above) and two routines. What the app sent is in the server's log.
    void installRoutines();
    void seedRoutines();
    void routinesChanged();
    QJsonArray routineList;
    QMap<QString, QJsonArray> routineRuns; // by routine
    std::optional<QPair<int, QString>> routineFailure;
    QString routineProblem; // of routines.problem: routines.json could not be read

    // boards.* (fakeboards.cpp, docs/api.md "Jira boards"). `seedBoards` adds the capability and chooses two invented
    // boards. No Jira anywhere: a send only says what was asked, and the test moves it on with `setSend`.
    void installBoards();
    void seedBoards();
    void boardsChanged(quint64 id);
    /// Puts the send of this ticket in the board's column, or takes it out with an empty object; pushes boards_changed.
    void setSend(quint64 board, const QString &key, const QJsonObject &send);
    QList<QJsonObject> boardViews;                             // BoardView, in the order chosen
    QList<QPair<QString, QJsonObject>> boardCalls;             // boards.send, retry, remove, move and refresh, as asked
    bool boardSendDeferred = false;                            // holds the answer of boards.send until released
    QString boardSendAgent;                                    // boards.send answers at once that this agent has it
    int boardCount(const QString &method) const;
    // boards.move, offered with the capability `board_moves`, which seedBoards leaves out.
    bool boardMoveDeferred = false;                            // holds the answer until released
    QString boardMoveProblem;                                  // refuses with this sentence
    QJsonArray boardMoveChoose;                                // asks once which of these statuses is meant
    /// Puts the ticket into the column of this status, as a move in Jira would.
    void moveTicket(quint64 board, const QString &key, const QString &status);

    // calendar.* and hold.* (fakecalendar.cpp, docs/api.md "Calendar and held notifications"), answered from the
    // fixtures of crates/proto. `seedCalendar` adds the capabilities. Nothing here goes to Google.
    void installCalendar();
    void seedCalendar();
    void calendarWithoutClient();
    void calendarFree(int minutes);                 // a meeting with a call link begins in that long
    void calendarInMeeting(int held);               // a meeting runs and holds
    void calendarProblem();                         // the row says that an account must sign in again
    void holdByHand(int minutes, int held);
    void holdOff();
    void endSignIn(const QString &problem);         // empty: it worked
    void calendarChanged();
    void holdChanged();
    QJsonObject calendarAccounts, calendarNow, holdState{{"on", false}, {"held", 0}};
    QString calendarSignInUrl = QStringLiteral("http://127.0.0.1:8099/o/oauth2/v2/auth?state=stand-in");
    QPointer<QLocalSocket> signInLink;              // the connection of the sign-in that waits
    int calendarCancelled = 0, calendarSignInsClosed = 0;
    QList<QJsonObject> calendarClients;             // params of calendar.set_client
    bool calendarClientDeferred = false;            // holds its answer until the test releases it
    std::optional<QPair<int, QString>> calendarClientFailure;
    bool calendarSignInEndsLate = false;            // a closed sign-in waits on until `endSignIn`
    QList<int> holdStarts;                          // minutes of hold.start

    // copies.* (fakecopies.cpp, docs/api.md "Copies"). `seedCopies` adds the capability and invented copies. A job
    // goes on only when the test moves it with `moveJob` and `endJob`.
    void installCopies();
    void seedCopies();
    QList<QJsonObject> copies, removedCopies;
    std::optional<QJsonObject> job;
    QJsonObject buildNames;
    QList<QJsonObject> copyLists, copyFrees, copyRestores, copyNames; // params
    int copyStops = 0;
    bool freeDeferred = false, listDeferred = false, restoreDeferred = false;
    std::optional<QPair<int, QString>> freeFailure, restoreFailure;
    QJsonObject copiesAnswer(bool withList = true) const;
    void pushCopies(bool withList = true);
    /// The result of one copy of the running job; `state` is removed, kept or not_known.
    void moveJob(const QString &id, const QString &state, const QString &reason = {});
    void endJob(qint64 freed);

    // Kinds of agent (fakekinds.cpp, docs/api.md "Agent kinds"). `seedOpenCode` adds the capability; agents.kinds then
    // answers `kinds`, at first Core's fixture, and agents.programs names OpenCode too.
    void installKinds();
    void seedOpenCode();
    QJsonArray kinds;
    int kindsAsked = 0;
    int kindsFailures = 0; // the next answers of agents.kinds are errors
    QMap<QString, QJsonArray> hostClis; // host name -> the `clis` of hosts.check
    QStringList hostChecks;             // the names hosts.check was asked about

    // Direct terminal (docs/api.md "Direct terminal"). `capabilities` is what system.ping answers: empty is an older Core
    // (tests clear it for that),
    // which also answers -32601 to the methods below. `stopAllDefer` holds the answer of runs.stop_all until the test
    // releases it. The lists are what the app sent.
    QStringList capabilities{"direct_terminal", "pulls", "search"};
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
    QJsonObject lastCredentialSave; // the params of the last credentials.save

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
    void pushNotice(const QString &kind, const QString &title, const QString &body, const QString &sessionId = {}, const QString &questionId = {});

    // sessions.workers and sessions.worker (docs/api.md "Workers"). An agent without an entry has `main` alone.
    // A false `workersMethod` answers "method not found" (an older Core).
    bool workersMethod = true, workersSupported = true;
    QMap<QString, QJsonArray> workers;
    /// The task sessions.worker answers for a worker of the demo.
    QString workerTask(const QString &worker) const;
    /// Above 0: that many numbered steps instead of the demo ones.
    int workerSteps = 0;
    // sessions.answer (docs/api.md "Questions"): the steps Core would answer for the session's agent. A false
    // `answersMethod` is an older Core. `answers` is what the app sent; `answerFailure` (code, message) refuses the
    // next one; `failingAnswers` refuses every answer of these sessions; `holdsPrompt` keeps the agent from coming
    // back to its prompt after text to a dialog.
    bool answersMethod = true, holdsPrompt = false;
    QList<QJsonObject> answers;
    std::optional<QPair<int, QString>> answerFailure;
    QSet<QString> failingAnswers;
    QMap<QString, QList<sy::Question>> nextQuestions;
    /// The agent asks; `then` follow one by one as each is answered.
    void ask(const QString &id, const sy::Question &question, const QList<sy::Question> &then = {});
    /// The agent's turn ends and it waits at its prompt.
    void finishTurn(const QString &id, const QString &saying);
    /// One agent for each thing the orange dropdown can show, the Mac demo's cases (ids "q-...").
    void seedQuestions();

    // sessions.pin and projects.* (docs/api.md "Pins and project colours"). A false `projectsMethod` is an older Core.
    bool projectsMethod = true;
    QMap<QString, QString> projectColors; // repo path ("" is Scratch) -> colour
    QList<QJsonObject> pins, colorCalls;  // what the app sent
    /// Folders for the demo agents, a pin and two colours, for pictures of the grouped sidebar.
    void seedProjects();

    // inbox.act, inbox.people and inbox.draft_comment (docs/api.md "Changing an item"). `actDeferred` holds the answer
    // until the test releases it; `actFailure` is {code, sentence}.
    QList<QJsonObject> acts, peopleQueries;
    int opens = 0;
    bool actDeferred = false;
    std::optional<QPair<int, QString>> actFailure;
    QString draftedComment = QStringLiteral("The gateway ran out of ports. The alarm is on its way.");

    // templates.* (docs/api.md "Templates"). A false `templatesMethod` is an older Core.
    bool templatesMethod = true;
    QList<QJsonObject> templates, templateSaves;
    /// Two templates with blanks, one of them for tickets.
    void seedTemplates();

    void setDiff(const QString &sessionId, const QString &patch) { diffs[sessionId] = patch; }

    /// Change a session and push `session_changed`.
    void setState(const QString &id, sy::SessionState state, std::optional<sy::WaitingReason> reason = std::nullopt);
    void installFollow();
    void pushSession(const sy::Session &session);
    /// The turn a waiting switch waits for has ended.
    void finishSwitch(const QString &id);

private:
    void switchNow(const QString &id, const sy::AgentKind &to);
    FakeReply withSession(const QJsonObject &params, const std::function<FakeReply(sy::Session &)> &then);
    void install();
    void stepInstall(int percent);
    FakeServer::Handler m_connect;
    int m_nextId = 100;
    FakeServer &m_server;
};
