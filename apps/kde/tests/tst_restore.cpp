// Quit and reopen: the app puts the view back, and closing or quitting never ends an agent.
#include <QApplication>
#include <QRegularExpression>
#include <QTemporaryDir>
#include <QtTest>
#include <csignal>

#include "app/appcontroller.h"
#include "app/mainwindow.h"
#include "app/terminalslot.h"
#include "app/viewstate.h"
#include "testing/fakedaemon.h"

using namespace sy;

namespace {
// One "run" of the app against a long-lived fake Core: a controller with its saved view, connected.
struct Run {
    ViewState view;
    AppController controller;
    Run(const QString &iniPath, const QString &socket) : view(iniPath)
    {
        controller.setViewState(&view);
        controller.client()->setReconnectDelays(20, 100);
        controller.connectToCore(socket);
    }
    bool loaded() { return QTest::qWaitFor([&] { return controller.connectionState() == "connected" && controller.agentCount() > 0; }, 4000); }
    void settle() { QTest::qWait(150); view.sync(); }
};
} // namespace

class TstRestore : public QObject {
    Q_OBJECT
    QTemporaryDir m_dir;
    QString ini() const { return m_dir.filePath("view-state.ini"); }
    QString sock() const { return m_dir.filePath("core.sock"); }
private slots:
    void init() { QFile::remove(ini()); }

    void theOpenAgentComesBackAtItsTerminal()
    {
        FakeServer server(sock());
        FakeDaemon daemon(server);
        daemon.seedDemo();
        QVERIFY(server.listen());
        {
            Run first(ini(), sock());
            QVERIFY(first.loaded());
            first.controller.openAgent("s3", "diff");
            first.settle();
        }
        Run second(ini(), sock());
        QVERIFY(second.loaded());
        QCOMPARE(second.controller.selectedAgentId(), QString("s3"));
        QCOMPARE(second.controller.panel(), QString()); // the open panel is not saved
    }

    void aGoneAgentFallsBackToTheFirstOneWaitingOnMe()
    {
        FakeServer server(sock());
        FakeDaemon daemon(server);
        daemon.seedDemo();
        QVERIFY(server.listen());
        {
            Run first(ini(), sock());
            QVERIFY(first.loaded());
            first.controller.openAgent("s3", "terminal");
            first.settle();
        }
        daemon.sessions.remove("s3");
        Run second(ini(), sock());
        QVERIFY(second.loaded());
        const QString picked = second.controller.selectedAgentId();
        QVERIFY(!picked.isEmpty());
        QCOMPARE(second.controller.selectedAgent().value("state").toString(), QString("waiting_on_me"));
        QCOMPARE(picked, second.controller.agentModel()->all().first().id); // first in the sidebar, and waiting agents lead it
    }

    void withNobodyWaitingAGoneAgentFallsBackToTheInbox()
    {
        FakeServer server(sock());
        FakeDaemon daemon(server);
        daemon.seedDemo();
        QVERIFY(server.listen());
        {
            Run first(ini(), sock());
            QVERIFY(first.loaded());
            first.controller.openAgent("s3", "terminal");
            first.settle();
        }
        daemon.sessions.remove("s3");
        for (auto &s : daemon.sessions) if (s.state == SessionState::WaitingOnMe) s.state = SessionState::Running;
        Run second(ini(), sock());
        QVERIFY(second.loaded());
        QCOMPARE(second.controller.selectedAgentId(), QString());
        QCOMPARE(second.controller.section(), QString("inbox"));
    }

    void pagesFiltersAndSidebarWidthComeBack()
    {
        FakeServer server(sock());
        FakeDaemon daemon(server);
        daemon.seedDemo();
        QVERIFY(server.listen());
        {
            Run first(ini(), sock());
            QVERIFY(first.loaded());
            first.controller.setSection("skills");
            first.controller.setSettingsSection("credentials");
            first.controller.setInboxFilter("github", true, false);
            first.controller.setAgentSearch("jenkins");
            first.controller.setSkillFilters({{"cli", "claude"}, {"kind", "plugin"}, {"scope", "user"}, {"text", "tera"}});
            first.controller.setSidebarWidth(333);
            QVERIFY(!first.controller.property("toolsOpen").toBool()); // closed at first
            first.controller.setProperty("toolsOpen", true);
            first.settle();
        }
        Run second(ini(), sock());
        QCOMPARE(second.controller.section(), QString("skills"));
        QCOMPARE(second.controller.settingsSection(), QString("credentials"));
        QCOMPARE(second.controller.inboxFilter().value("source").toString(), QString("github"));
        QVERIFY(second.controller.inboxFilter().value("unseenOnly").toBool());
        QCOMPARE(second.controller.agentSearch(), QString("jenkins"));
        QCOMPARE(second.controller.skillFilters().value("text").toString(), QString("tera"));
        QCOMPARE(second.controller.skillFilters().value("kind").toString(), QString("plugin"));
        QCOMPARE(second.controller.sidebarWidth(), 333);
        QVERIFY(second.controller.property("toolsOpen").toBool());
        QVERIFY(second.loaded());
        QCOMPARE(second.controller.selectedAgentId(), QString()); // the skills page was open, not an agent
        QCOMPARE(second.controller.agents()->rowCount(), 1);       // the search filter applies again
    }

    void terminalsComeBackWithNameAndFolderAndTheirShellsStartAnew()
    {
        FakeServer server(sock());
        FakeDaemon daemon(server);
        daemon.seedDemo();
        QVERIFY(server.listen());
        QString id;
        int agents = 0;
        {
            Run first(ini(), sock());
            QVERIFY(first.loaded());
            agents = first.controller.agentCount();
            id = first.controller.shells()->add("/work/infra");
            first.controller.shells()->rename(id, "Build");
            first.controller.shells()->setOpen(id, true);
            first.settle();
        }
        // What is kept is the id, the name and the folder: nothing that was typed or shown.
        QSettings kept(ini(), QSettings::IniFormat);
        kept.beginGroup("terminals");
        QStringList keys = kept.allKeys();
        keys.sort();
        QCOMPARE(keys, (QStringList{"1/folder", "1/id", "1/name", "size"}));
        kept.endGroup();
        Run second(ini(), sock());
        QCOMPARE(second.controller.shells()->rows().size(), 1);
        QCOMPARE(second.controller.shells()->nameOf(id), QString("Build"));
        QCOMPARE(second.controller.shells()->folderOf(id), QString("/work/infra"));
        QVERIFY(second.controller.shells()->openNames().isEmpty()); // no shell until the row is opened
        QVERIFY(second.loaded());
        QCOMPARE(second.controller.agentCount(), agents); // and it is no agent
    }

    void aFileWithAHugeListOfTerminalsOnlyGivesTheFirstOnes()
    {
        {
            QSettings file(ini(), QSettings::IniFormat);
            file.beginWriteArray("terminals");
            for (int i = 0; i < 5000; ++i) {
                file.setArrayIndex(i);
                file.setValue("id", QString("term-%1").arg(i));
                file.setValue("name", QString("t%1").arg(i));
                file.setValue("folder", "/work");
            }
            file.endArray();
        }
        ViewState view(ini());
        QCOMPARE(view.terminals().size(), 200);
    }

    void windowGeometryComesBack()
    {
        {
            ViewState view(ini());
            AppController controller;
            controller.setViewState(&view);
            MainWindow window(&controller);
            window.resize(701, 555);
            window.show();
            QTest::qWait(100);
            window.saveGeometryNow();
        }
        ViewState view(ini());
        AppController controller;
        controller.setViewState(&view);
        MainWindow window(&controller);
        QCOMPARE(window.size(), QSize(701, 555));
    }

    void closingToTheTrayEndsNoAgentAndTheAppEndingEndsOnlyItsTerminals()
    {
        FakeServer server(sock());
        FakeDaemon daemon(server);
        daemon.seedDemo();
        daemon.attachArgv = {"sh", "-c", "exec sleep 100000"};
        QVERIFY(server.listen());
        const auto before = daemon.sessions;
        int pid = 0;
        {
            Run run(ini(), sock());
            MainWindow window(&run.controller);
            window.setTrayAvailable([] { return true; }); // the container has no tray; with none, closing is quitting
            window.show();
            QVERIFY(run.loaded());
            run.controller.openAgent("s3", "terminal");
            QVERIFY(QTest::qWaitFor([&] { return window.terminalHost()->processId("s3") > 0; }, 8000));
            pid = window.terminalHost()->processId("s3");
            window.close(); // hides to the tray
            QVERIFY(!window.isVisible());
            QVERIFY(window.terminalHost()->isProcessAlive("s3")); // still running: closing is not quitting
        } // quitting: window, terminals and controller are destroyed
        QVERIFY2(QTest::qWaitFor([&] { return ::kill(pid, 0) != 0; }, 4000), "the terminal's program should end when the app is gone");
        for (const auto &[method, params] : server.requests()) {
            // The app asks whether Core can remove agents with an empty list, which changes nothing.
            if (method == QLatin1String("sessions.remove") && params.value("ids").toArray().isEmpty()) continue;
            static const QRegularExpression changes(
                R"(^sessions\.(finish|discard|retry|graduate|create|link_source)$|\.(save|delete|add|remove|set_token|set_enabled|install|update)$)");
            QVERIFY2(!changes.match(method).hasMatch(), qPrintable("quit must not change anything on Core, but sent " + method));
        }
        QCOMPARE(daemon.sessions.size(), before.size());
        for (auto it = before.cbegin(); it != before.cend(); ++it) QCOMPARE(daemon.sessions.value(it.key()).state, it->state);
    }
};

int main(int argc, char **argv)
{
    qputenv("QT_QUICK_BACKEND", "software");
    QApplication app(argc, argv);
    registerSwitchyardQmlTypes();
    TstRestore test;
    return QTest::qExec(&test, argc, argv);
}
#include "tst_restore.moc"
