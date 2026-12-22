// The real `yard run` in a real Konsole part, against the fake Core: an agent's CLI starts when Core asks this app for a
// terminal, keeps running while the window is hidden, and Quit ends it with `cause: stopped` before the app exits.
// The CLI is a small shell script. Needs the yard binary (SY_YARD, default /usr/local/bin/yard); skips without it.
#include <QApplication>
#include <QFile>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QtTest>

#include "app/appcontroller.h"
#include "app/mainwindow.h"
#include "testing/fakedaemon.h"

using namespace sy;

namespace {
class AllowAll : public AdminAuthenticator {
public:
    void authenticate(Done done) override { done(true, {}); }
};
QString yardPath() { return qEnvironmentVariable("SY_YARD", "/usr/local/bin/yard"); }
QByteArray readAll(const QString &path)
{
    QFile f(path);
    return f.open(QIODevice::ReadOnly) ? f.readAll() : QByteArray();
}
} // namespace

class TstDirect : public QObject {
    Q_OBJECT
private slots:
    void yardRunStartsOnTerminalWantedSurvivesAHiddenWindowAndQuitStopsIt()
    {
        if (!QFileInfo(yardPath()).isExecutable()) QSKIP("no yard binary (SY_YARD)");
        QTemporaryDir dir;
        const QString ticks = dir.filePath("ticks");
        const QString ended = dir.filePath("ended");
        QString script = QStringLiteral("trap 'echo term > '%1'; exit 0' TERM; while :; do echo x >> '%2'; sleep 0.1; done").arg(ended, ticks);
        qputenv("SWITCHYARD_SOCKET", dir.filePath("core.sock").toUtf8());

        FakeServer server(dir.filePath("core.sock"));
        FakeDaemon daemon(server);
        daemon.capabilities = {"direct_terminal"};
        daemon.seedDemo();
        daemon.attachArgv = {yardPath(), "run", "s3"}; // what Core's sessions.attach_command answers with the capability
        daemon.launch = QJsonObject{{"run_id", "r1"}, {"generation", 1}, {"kind", "local"}, {"argv", QJsonArray{"sh", "-c", script}},
                                    {"env", QJsonObject()}, {"cwd", dir.path()}, {"stop", QJsonObject{{"term_wait_ms", 3000}, {"kill_wait_ms", 1000}}}};
        QVERIFY(server.listen());

        AllowAll auth;
        AppController controller;
        controller.setAuthenticator(&auth);
        controller.client()->setReconnectDelays(50, 200);
        MainWindow window(&controller, &auth);
        window.setTrayAvailable([] { return true; });
        int quits = 0;
        window.setQuitter([&] { ++quits; });
        window.resize(1000, 700);
        window.show();
        controller.connectToCore(server.socketPath());
        QVERIFY(QTest::qWaitFor([&] { return controller.connectionState() == "connected" && controller.agentCount() > 0; }, 5000));
        QVERIFY(QTest::qWaitFor([&] { return !daemon.registered.isEmpty(); }, 3000));

        // Core asks this app for a terminal: yard run claims, starts the CLI, and tells Core.
        daemon.wantTerminal("s3");
        QVERIFY2(QTest::qWaitFor([&] { return !daemon.claims.isEmpty() && !daemon.startedRuns.isEmpty(); }, 15000), "yard run did not claim and start");
        QCOMPARE(daemon.claims.at(0).value("session_id").toString(), QString("s3"));
        QCOMPARE(daemon.claims.at(0).value("client_id").toString(), controller.clientId()); // from SWITCHYARD_CLIENT_ID, set by the app
        QCOMPARE(daemon.startedRuns.at(0).value("run_id").toString(), QString("r1"));
        QVERIFY(QTest::qWaitFor([&] { return readAll(ticks).size() > 4; }, 5000));

        // The window goes to the tray: the CLI goes on.
        window.close();
        QVERIFY(!window.isVisible());
        const auto before = readAll(ticks).size();
        QTest::qWait(800);
        QVERIFY2(readAll(ticks).size() > before, "the CLI stopped while the window was hidden");
        QVERIFY(daemon.exitedRuns.isEmpty());

        // Quit: the owner confirms, Core is told to stop everything, yard run reports `stopped`, and only then the app goes.
        window.showMainWindow();
        QSignalSpy asked(&controller, &AppController::quitAsked);
        window.requestQuit();
        QCOMPARE(asked.size(), 1);
        QVERIFY(asked.at(0).at(0).toStringList().contains("Jenkins agent image"));
        QCOMPARE(quits, 0);
        controller.confirmQuit();
        QVERIFY2(QTest::qWaitFor([&] { return quits == 1; }, 15000), "the app did not exit");
        QCOMPARE(daemon.stopAllCalls.size(), 1);
        QCOMPARE(daemon.exitedRuns.size(), 1); // reported before the app exited
        QCOMPARE(daemon.exitedRuns.at(0).value("cause").toString(), QString("stopped"));
        QCOMPARE(daemon.exitedRuns.at(0).value("run_id").toString(), QString("r1"));
        QVERIFY(QFile::exists(ended)); // the CLI got SIGTERM and ended
    }
};

QTEST_MAIN(TstDirect)
#include "tst_direct.moc"
