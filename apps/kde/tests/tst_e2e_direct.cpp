// The app against the REAL Core with the direct terminal on (SWITCHYARD_DIRECT_TERMINAL=1), the real `yard run` and the fake
// agent CLI, in real Konsole parts. Driven by scripts/e2e-direct.sh; skips without that setup.
//
// Scenario: two agents start, typing reaches the CLI, switching keeps both running, Quit asks, stops and the agents come
// back with Continue, a crashed app does the same, and a killed Core is found again by the CLI that kept running.
#include <QApplication>
#include <QJSEngine>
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
            QVERIFY2(run.waitFor([&] { return !run.window->terminalHost()->isProcessAlive(a) && !run.window->terminalHost()->isProcessAlive(b); }, 5000), "the agents were still running when the app exited");
        }

        // ---- reopen: both are interrupted, Continue brings them back with their conversation
        {
            AppRun run(ini, socket);
            QVERIFY(run.connected());
            for (const QString &id : {a, b}) {
                QVERIFY2(run.waitFor([&] { return run.session(id) && run.session(id)->waitingReason == WaitingReason::Interrupted; }, 20000),
                         qPrintable("not interrupted after Quit: " + id + (id == a ? " (a) " : " (b) ") + describe(run, a) + " | " + describe(run, b)));
                QCOMPARE(run.session(id)->interruption->cause, QString("app_quit"));
            }
            QCOMPARE(run.window->terminalHost()->agents().size(), 0); // nothing starts by itself
            run.controller.continueAgent(b, {});
            QVERIFY2(run.waitFor([&] { return run.window->terminalHost()->hasTerminal(b) && run.session(b)->terminal == TerminalStatus::Live; }),
                     qPrintable("Continue did not bring the agent back: " + describe(run, b)));
            run.controller.openAgent(b, "terminal");
            QVERIFY2(run.typeGatedCommand(b, "b"), "typing after Continue did not reach the agent");
        } // the app is gone with no Quit: what a crash does to the terminals

        // ---- after the crash: the agent is interrupted again (its terminal was closed), and Continue works
        {
            AppRun run(ini, socket);
            QVERIFY(run.connected());
            QVERIFY2(run.waitFor([&] { return run.session(b) && run.session(b)->waitingReason == WaitingReason::Interrupted; }, 30000),
                     qPrintable("after a crash: " + describe(run, b)));
            qInfo() << "after the crash:" << describe(run, b);
            run.controller.continueAgent(b, {});
            QVERIFY2(run.waitFor([&] { return run.window->terminalHost()->hasTerminal(b) && run.session(b)->terminal == TerminalStatus::Live; }),
                     qPrintable("Continue after a crash: " + describe(run, b)));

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
