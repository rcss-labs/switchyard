// The app against the REAL Core with the direct terminal on (SWITCHYARD_DIRECT_TERMINAL=1), the real `yard run` and the fake
// agent CLI, in real Konsole parts. Driven by scripts/e2e-direct.sh; skips without that setup.
//
// Scenario: two agents start, typing reaches the CLI, switching keeps both running, Quit asks, stops and the agents come
// back with Continue, a crashed app does the same, and a killed Core is found again by the CLI that kept running.
#include <QApplication>
#include <QJSEngine>
#include <QJsonDocument>
#include <QProcess>
#include <QQmlEngine>
#include <QQuickStyle>
#include <QQuickWidget>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QtTest>
#include <csignal>

#include "app/appcontroller.h"
#include "app/mainwindow.h"
#include "app/terminalslot.h"
#include "app/viewstate.h"

using namespace sy;

namespace {
class AllowAll : public AdminAuthenticator {
public:
    void authenticate(Done done) override { done(true, {}); }
};

QList<QQuickItem *> visualItems(QQuickItem *root)
{
    QList<QQuickItem *> out;
    for (auto *child : root->childItems()) { out << child; out << visualItems(child); }
    return out;
}

struct AppRun;
QString describe(AppRun &run, const QString &id);
struct AppRun {
    AllowAll auth;
    ViewState view;
    AppController controller;
    std::unique_ptr<MainWindow> window;
    int quits = 0;
    AppRun(const QString &ini, const QString &socket) : view(ini)
    {
        controller.setAuthenticator(&auth);
        controller.setViewState(&view);
        controller.client()->setReconnectDelays(50, 200);
        window = std::make_unique<MainWindow>(&controller, &auth);
        window->setTrayAvailable([] { return true; });
        window->setQuitter([this] { ++quits; });
        window->resize(1360, 860);
        window->show();
        controller.connectToCore(socket);
    }
    bool connected() { return QTest::qWaitFor([&] { return controller.connectionState() == "connected" && controller.directTerminal(); }, 15000); }
    bool sceneShows(const QString &text)
    {
        for (auto *item : visualItems(window->quickWidget()->rootObject()))
            if (item->property("text").toString().contains(text)) return true;
        return false;
    }
    QQuickItem *itemNamed(const QString &name)
    {
        for (auto *item : visualItems(window->quickWidget()->rootObject())) if (item->objectName() == name) return item;
        return nullptr;
    }
    std::optional<Session> session(const QString &id) { return controller.agentModel()->find(id); }
    bool waitFor(const std::function<bool()> &pred, int ms = 30000) { return QTest::qWaitFor(pred, ms); }
    QString create(const QString &name)
    {
        QJSEngine &js = *window->quickWidget()->engine();
        js.globalObject().setProperty("out", js.newObject());
        auto callback = js.evaluate("(function(ok, r, m) { out.done = true; out.ok = ok; out.id = r ? r.id : ''; out.message = m })");
        controller.createAgent({{"name", name}, {"workspace", "scratch"}, {"agent", "claude"}, {"policy", controller.policyNames().value(0)},
                                {"host", controller.hostNames().value(0)}, {"planFirst", false}, {"firstPrompt", ""}}, callback);
        if (!QTest::qWaitFor([&] { return js.globalObject().property("out").property("done").toBool(); }, 10000)) return {};
        if (!js.globalObject().property("out").property("ok").toBool()) { qWarning() << js.globalObject().property("out").property("message").toString(); return {}; }
        return js.globalObject().property("out").property("id").toString();
    }
    // The fake CLI starts with Claude's trust dialog ("No, exit" preselected): Down, Enter, like the owner answering it.
    void answerTrust(const QString &id)
    {
        QTest::qWait(1000); // the dialog is drawn by now
        window->terminalHost()->sendInput(id, "\033[B");
        QTest::qWait(300);
        window->terminalHost()->sendInput(id, "\r");
        QTest::qWait(500);
    }
    // The agent asks about a gated command: typed into its terminal, it reaches Core as an approval.
    bool typeGatedCommand(const QString &id, const QString &what)
    {
        const int before = pendingFor(id);
        if (!window->terminalHost()->sendInput(id, "run curl https://e2e.example/" + what + "\r")) return false;
        if (waitFor([&] { return pendingFor(id) > before; }, 20000)) return true;
        // What a person would look at: the process tree and the folder of the agent.
        QProcess ps;
        ps.start("ps", {"-eo", "pid,ppid,stat,args", "--forest"});
        ps.waitForFinished(3000);
        qWarning().noquote() << "processes:\n" + ps.readAllStandardOutput();
        qWarning().noquote() << "agent:" << describe(*this, id) << "path:" << session(id)->path;
        QProcess ls;
        ls.start("ls", {"-la", session(id)->path, session(id)->path + "/.switchyard"});
        ls.waitForFinished(3000);
        qWarning().noquote() << ls.readAllStandardOutput() << ls.readAllStandardError();
        return false;
    }
    int pendingFor(const QString &id)
    {
        int n = -1;
        bool done = false;
        controller.callRpc("approvals.list", {{"session_id", id}, {"pending_only", true}}, [&](const RpcResult &r) { n = r.ok ? r.result.toArray().size() : -1; done = true; });
        QTest::qWaitFor([&] { return done; }, 3000);
        return n;
    }
};

// What Core itself answers to sessions.get right now (not the app's model), and what is still running on this machine.
QString raw(AppRun &run, const QString &id)
{
    QString out;
    bool done = false;
    run.controller.callRpc("sessions.get", {{"id", id}}, [&](const RpcResult &r) {
        const auto o = r.result.toObject();
        out = QString::fromUtf8(QJsonDocument(QJsonObject{{"state", o.value("state")}, {"waiting_reason", o.value("waiting_reason")}, {"terminal", o.value("terminal")},
                                                          {"interruption", o.value("interruption")}, {"last_event_at", o.value("last_event_at")}}).toJson(QJsonDocument::Compact));
        done = true;
    });
    QTest::qWaitFor([&] { return done; }, 3000);
    return out;
}
QString agentProcesses()
{
    QProcess ps;
    ps.start("sh", {"-c", "ps -eo pid,ppid,stat,args | grep -E 'yard run|fake-agent' | grep -v grep | cut -c1-120"});
    ps.waitForFinished(3000);
    const QString out = QString::fromUtf8(ps.readAllStandardOutput()).trimmed();
    return out.isEmpty() ? QString("none") : out;
}
QString describe(AppRun &run, const QString &id)
{
    const auto s = run.session(id);
    if (!s) return "no session";
    return QString("state=%1 terminal=%2 reason=%3 cause=%4 failure=%5").arg(toWire(s->state), toWire(s->terminal), s->waitingReason ? toWire(*s->waitingReason) : "-",
                                                                          s->interruption ? s->interruption->cause : "-", s->failureReason);
}
} // namespace

class TstE2eDirect : public QObject {
    Q_OBJECT
    QTemporaryDir m_dir;
    QProcess m_core;
    void startCore()
    {
        if (m_core.state() != QProcess::NotRunning) { m_core.terminate(); if (!m_core.waitForFinished(5000)) { m_core.kill(); m_core.waitForFinished(5000); } }
        QFile::remove(qEnvironmentVariable("SWITCHYARD_SOCKET"));
        auto env = QProcessEnvironment::systemEnvironment();
        env.insert("SWITCHYARD_DIRECT_TERMINAL", "1");
        m_core.setProcessEnvironment(env);
        m_core.setProcessChannelMode(QProcess::ForwardedErrorChannel);
        m_core.setStandardOutputFile(qEnvironmentVariable("SY_CORE_LOG"), QIODevice::Append);
        m_core.start(qEnvironmentVariable("SY_CORE_BIN"), {});
        QVERIFY(m_core.waitForStarted(5000));
        QVERIFY(QTest::qWaitFor([&] { return QFileInfo(qEnvironmentVariable("SWITCHYARD_SOCKET")).exists(); }, 10000));
    }
private slots:
    void cleanupTestCase()
    {
        if (m_core.state() != QProcess::NotRunning) { m_core.terminate(); m_core.waitForFinished(5000); m_core.kill(); }
    }

    // The rest of what the app does with a real Core: create, approve (the agent restarts in the same terminal), the diff,
    // the saved view after a restart, a plan that gates the agent, and a session that cannot be prepared.
    void createApproveDiffReopenPlanAndFailedAgent()
    {
        const QString socket = qEnvironmentVariable("SWITCHYARD_SOCKET");
        if (socket.isEmpty() || qEnvironmentVariable("SY_CORE_BIN").isEmpty()) QSKIP("run scripts/e2e-core.sh with SY_E2E_INNER=e2e-direct-inner.sh");
        if (m_core.state() == QProcess::NotRunning) startCore();
        if (QTest::currentTestFailed()) return;
        const QString ini = m_dir.filePath("view-state-2.ini");
        QString id, path;
        {
            AppRun run(ini, socket);
            QVERIFY2(run.connected(), "never connected to the real Core");
            id = run.create("e2e-scratch");
            QVERIFY(!id.isEmpty());
            run.controller.openAgent(id, "terminal");
            QVERIFY2(run.waitFor([&] { return run.window->terminalHost()->hasTerminal(id) && run.session(id) && run.session(id)->terminal == TerminalStatus::Live; }),
                     qPrintable("did not start: " + describe(run, id)));
            path = run.session(id)->path;
            run.answerTrust(id);
            const int pidBefore = run.window->terminalHost()->processId(id);

            // A gated network command asks; the warning is shown in full next to the buttons.
            QVERIFY2(run.typeGatedCommand(id, "x"), "no approval arrived");
            QString approvalId;
            run.controller.callRpc("approvals.list", {{"session_id", id}, {"pending_only", true}}, [&](const RpcResult &r) {
                const auto list = r.result.toArray();
                if (!list.isEmpty()) approvalId = list.first().toObject().value("id").toString();
            });
            QVERIFY(run.waitFor([&] { return !approvalId.isEmpty(); }, 5000));
            const QString warning = run.controller.selectedAgent().value("firstApprovalWarning").toString();
            QVERIFY2(!warning.isEmpty(), "Core sent no warning for a network approval");
            QVERIFY2(run.waitFor([&] { return run.sceneShows(warning); }, 5000), "the warning is not on screen");
            QJSEngine &js = *run.window->quickWidget()->engine();
            js.globalObject().setProperty("out", js.newObject());
            auto decided = js.evaluate("(function(ok, r, m) { out.decided = ok; out.decideMessage = m })");
            run.controller.decideApproval(approvalId, "once", "", decided);
            QVERIFY2(run.waitFor([&] { return js.globalObject().property("out").property("decided").toBool(); }, 15000),
                     qPrintable(js.globalObject().property("out").property("decideMessage").toString()));
            // Core restarts the agent with its conversation in the same terminal: the same yard run, no new attach.
            QVERIFY2(run.waitFor([&] { return run.session(id)->state == SessionState::Running && run.session(id)->terminal == TerminalStatus::Live; }, 30000),
                     qPrintable("after approving: " + describe(run, id)));
            QTest::qWait(1500);
            QCOMPARE(run.window->terminalHost()->processId(id), pidBefore);
            QVERIFY(run.window->terminalHost()->isProcessAlive(id));
            QVERIFY(!run.itemNamed("endedBar") || !run.itemNamed("endedBar")->isVisible());

            // What the sandbox cannot cover shows on the Info tab.
            QVERIFY2(run.waitFor([&] { return !run.controller.selectedAgent().value("knownGaps").toStringList().isEmpty(); }, 10000), "the session has no known_gaps");
            run.controller.openAgent(id, "info");
            QVERIFY(run.waitFor([&] { return run.sceneShows("Not covered by the sandbox"); }, 5000));

            // A change in the scratch folder shows in the Diff tab.
            QFile changed(path + "/e2e-change.txt");
            QVERIFY(changed.open(QIODevice::WriteOnly));
            changed.write("hello from the agent\n");
            changed.close();
            run.controller.openAgent(id, "diff");
            QVERIFY2(run.waitFor([&] { return run.sceneShows("e2e-change.txt"); }, 10000), "the diff does not show the change");
            QTest::qWait(300);
            run.view.sync();
        } // the app goes with no Quit: the agent is cut off, and comes back below

        AppRun again(ini, socket);
        QVERIFY(again.connected());
        QVERIFY2(again.waitFor([&] { return again.controller.selectedAgentId() == id; }, 10000), qPrintable("selected: " + again.controller.selectedAgentId()));
        QCOMPARE(again.controller.tabFor(id), QString("diff"));
        QVERIFY2(again.waitFor([&] { return again.sceneShows("e2e-change.txt"); }, 10000), "the Diff tab did not come back");
        QVERIFY2(again.waitFor([&] { return again.window->terminalHost()->hasTerminal(id); }, 30000), "the agent did not come back by itself");

        // A plan-first agent stays gated until its plan is approved.
        {
            QJSEngine &pj = *again.window->quickWidget()->engine();
            pj.globalObject().setProperty("pl", pj.newObject());
            auto planCb = pj.evaluate("(function(ok, r, m) { pl.done = true; pl.ok = ok; pl.id = r ? r.id : ''; pl.message = m })");
            again.controller.createAgent({{"name", "e2e-plan"}, {"workspace", "scratch"}, {"agent", "claude"}, {"policy", again.controller.policyNames().value(0)},
                                          {"host", again.controller.hostNames().value(0)}, {"planFirst", true}, {"firstPrompt", "add a feature"}}, planCb);
            QVERIFY(again.waitFor([&] { return pj.globalObject().property("pl").property("done").toBool(); }, 10000));
            QVERIFY2(pj.globalObject().property("pl").property("ok").toBool(), qPrintable(pj.globalObject().property("pl").property("message").toString()));
            const QString planId = pj.globalObject().property("pl").property("id").toString();
            again.controller.openAgent(planId, "plan");
            QVERIFY(again.waitFor([&] { return again.window->terminalHost()->hasTerminal(planId); }, 20000));
            again.answerTrust(planId);
            QVERIFY2(again.waitFor([&] { return again.controller.selectedAgent().value("waitingReason") == "plan_ready"; }, 30000), "the plan never became ready");
            QVERIFY(again.controller.selectedAgent().value("planFirst").toBool() && !again.controller.selectedAgent().value("planApproved").toBool());
            QVERIFY(again.waitFor([&] { return again.sceneShows("do the thing"); }, 10000));
            auto *approve = again.itemNamed("approvePlan");
            QVERIFY(approve && approve->isEnabled());
            QMetaObject::invokeMethod(approve, "clicked");
            QVERIFY2(again.waitFor([&] { return again.controller.selectedAgent().value("planApproved").toBool(); }, 10000), "approving the plan did not set plan_approved");
        }

        // A session that cannot be prepared ends failed, and the app shows Core's whole reason.
        QJSEngine &js = *again.window->quickWidget()->engine();
        js.globalObject().setProperty("bad", js.newObject());
        auto callback = js.evaluate("(function(ok, r, m) { bad.done = true; bad.ok = ok; bad.id = r ? r.id : ''; bad.message = m })");
        again.controller.createAgent({{"name", "e2e-bad"}, {"workspace", "worktree"}, {"repoPath", "/nonexistent/repo"}, {"branch", "e2e/bad"}, {"baseBranch", "main"},
                                      {"agent", "claude"}, {"policy", again.controller.policyNames().value(0)}, {"host", again.controller.hostNames().value(0)}}, callback);
        QVERIFY(again.waitFor([&] { return js.globalObject().property("bad").property("done").toBool(); }, 10000));
        const QString badId = js.globalObject().property("bad").property("id").toString();
        if (js.globalObject().property("bad").property("ok").toBool()) {
            again.controller.openAgent(badId, "terminal");
            QVERIFY2(again.waitFor([&] { return again.controller.selectedAgent().value("state") == "failed"; }, 15000), "the bad session never failed");
            const QString reason = again.controller.selectedAgent().value("failureReason").toString();
            QVERIFY2(!reason.isEmpty(), "a failed session has no failure_reason");
            QVERIFY(again.waitFor([&] { return again.sceneShows(reason); }, 5000));
            auto *button = again.itemNamed("failureDiscard");
            QVERIFY(button && button->isVisible());
            std::optional<RpcResult> discarded;
            again.controller.callRpc("sessions.discard", {{"id", badId}}, [&](const RpcResult &r) { discarded = r; });
            QVERIFY(again.waitFor([&] { return discarded.has_value(); }, 5000));
            QVERIFY2(discarded->ok, qPrintable(discarded->errorMessage));
        } else {
            qInfo() << "creating a bad worktree is refused up front:" << js.globalObject().property("bad").property("message").toString();
        }
    }

    void agentsStartTypeSwitchQuitComeBackAfterACrashAndACoreRestart()
    {
        const QString socket = qEnvironmentVariable("SWITCHYARD_SOCKET");
        if (socket.isEmpty() || qEnvironmentVariable("SY_CORE_BIN").isEmpty()) QSKIP("run scripts/e2e-direct.sh");
        const QString ini = m_dir.filePath("view-state.ini");
        startCore();
        if (QTest::currentTestFailed()) return;
        QString a, b;

        // ---- first run: start, type, switch
        {
            AppRun run(ini, socket);
            QVERIFY2(run.connected(), "never connected to Core with the direct terminal");
            a = run.create("e2e-a");
            b = run.create("e2e-b");
            QVERIFY(!a.isEmpty() && !b.isEmpty());
            for (const QString &id : {a, b})
                QVERIFY2(run.waitFor([&] { return run.window->terminalHost()->hasTerminal(id) && run.session(id) && run.session(id)->terminal == TerminalStatus::Live; }),
                         qPrintable("agent did not start: " + describe(run, id)));
            const int pidA = run.window->terminalHost()->processId(a), pidB = run.window->terminalHost()->processId(b);
            QVERIFY(pidA > 0 && pidB > 0 && pidA != pidB);
            QCOMPARE(run.window->terminalHost()->argvOf(a).mid(0, 2).first(), QString("env")); // yard run is started by the app

            run.answerTrust(a);
            run.answerTrust(b);
            run.controller.openAgent(a, "terminal");
            QVERIFY2(run.typeGatedCommand(a, "a"), "typing in the first terminal did not reach the agent");
            run.controller.openAgent(b, "terminal");
            run.controller.openAgent(a, "terminal");
            QTest::qWait(500);
            QCOMPARE(run.window->terminalHost()->processId(a), pidA); // switching leaves both programs as they were
            QCOMPARE(run.window->terminalHost()->processId(b), pidB);
            QVERIFY(run.window->terminalHost()->isProcessAlive(a) && run.window->terminalHost()->isProcessAlive(b));
            QCOMPARE(run.window->terminalHost()->currentAgent(), a);

            // ---- Quit asks about the working agent (b; a waits for an approval), stops both, then the app goes
            QSignalSpy asked(&run.controller, &AppController::quitAsked);
            run.window->requestQuit();
            QCOMPARE(asked.size(), 1);
            const auto names = asked.at(0).at(0).toStringList();
            QVERIFY2(names.contains("e2e-b") && !names.contains("e2e-a"), qPrintable(names.join(",")));
            QCOMPARE(run.quits, 0);
            run.controller.confirmQuit();
            QVERIFY2(run.waitFor([&] { return run.quits == 1; }, 20000), "the app did not exit after Quit");
            // Core was told by yard run (cause stopped) before the answer to runs.stop_all: it knows by now, with no wait.
            qInfo() << "right after Quit:" << describe(run, a) << "|" << describe(run, b);
            QTest::qWait(1500);
            qInfo() << "1.5 s after Quit:" << describe(run, a) << "|" << describe(run, b);
            qInfo() << "Core says (a):" << raw(run, a);
            qInfo() << "Core says (b):" << raw(run, b);
            qInfo().noquote() << "agent processes after Quit:" << agentProcesses();
            QVERIFY2(run.waitFor([&] { return !run.window->terminalHost()->isProcessAlive(a) && !run.window->terminalHost()->isProcessAlive(b); }, 5000), "the agents were still running when the app exited");
        }

        // ---- reopen: Core resumes both agents by itself (docs/direct-terminal.md section 6), with no prompt. The one that was
        // cut off while working waits for Continue; the app made a terminal for each when Core asked.
        {
            AppRun run(ini, socket);
            QVERIFY(run.connected());
            for (const QString &id : {a, b})
                QVERIFY2(run.waitFor([&] { return run.window->terminalHost()->hasTerminal(id) && run.session(id) && run.session(id)->terminal == TerminalStatus::Live; }),
                         qPrintable("the agent did not come back after Quit: " + describe(run, id) + " Core: " + raw(run, id)));
            QVERIFY2(run.waitFor([&] { return run.session(a)->waitingReason == WaitingReason::Interrupted; }, 15000), qPrintable("a: " + describe(run, a)));
            qInfo() << "after reopen, the idle agent (b):" << describe(run, b);
            qInfo().noquote() << "agent processes after reopen:" << agentProcesses();
            run.controller.continueAgent(a, {});
            QVERIFY2(run.waitFor([&] { return run.session(a)->state == SessionState::Running && run.session(a)->waitingReason != WaitingReason::Interrupted; }, 20000),
                     qPrintable("Continue did not restart the agent: " + describe(run, a)));
            QVERIFY2(run.waitFor([&] { return run.window->terminalHost()->isProcessAlive(a); }), "the terminal of a ended on Continue");
            run.controller.openAgent(a, "terminal");
            QVERIFY2(run.typeGatedCommand(a, "a2"), "typing after Continue did not reach the agent");
            run.controller.openAgent(b, "terminal");
            QVERIFY2(run.typeGatedCommand(b, "b"), "typing into the agent that came back idle did not reach it");
        } // the app is gone with no Quit: what a crash does to the terminals

        // ---- after the crash: both come back again, the Core killed and restarted, and the agent finds it
        {
            AppRun run(ini, socket);
            QVERIFY(run.connected());
            for (const QString &id : {a, b})
                QVERIFY2(run.waitFor([&] { return run.window->terminalHost()->hasTerminal(id) && run.session(id) && run.session(id)->terminal == TerminalStatus::Live; }, 40000),
                         qPrintable("the agent did not come back after a crash: " + describe(run, id) + " Core: " + raw(run, id)));
            qInfo() << "after the crash:" << describe(run, a) << "|" << describe(run, b);

            // ---- Core killed: the agent goes on, and finds the restarted Core
            const int pid = run.window->terminalHost()->processId(b);
            kill(m_core.processId(), SIGKILL);
            m_core.waitForFinished(5000);
            QVERIFY(run.waitFor([&] { return run.controller.connectionState() != "connected"; }, 10000));
            QTest::qWait(1500);
            QVERIFY2(run.window->terminalHost()->isProcessAlive(b), "the agent stopped when Core was killed");
            startCore();
            if (QTest::currentTestFailed()) return;
            QVERIFY2(run.connected(), "the app did not find the restarted Core");
            QVERIFY2(run.waitFor([&] { return run.session(b) && run.session(b)->terminal == TerminalStatus::Live && run.session(b)->state != SessionState::Failed; }, 40000),
                     qPrintable("after Core restarted: " + describe(run, b)));
            qInfo() << "after Core restarted:" << describe(run, b);
            QCOMPARE(run.window->terminalHost()->processId(b), pid);
            run.controller.openAgent(b, "terminal");
            QVERIFY2(run.typeGatedCommand(b, "again"), "the agent no longer reaches Core after it restarted");
        }
    }
};

int main(int argc, char **argv)
{
    qputenv("QT_QUICK_BACKEND", "software");
    QApplication app(argc, argv);
    QIcon::setFallbackThemeName(QStringLiteral("breeze"));
    QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));
    registerSwitchyardQmlTypes();
    TstE2eDirect test;
    return QTest::qExec(&test, argc, argv);
}
#include "tst_e2e_direct.moc"
