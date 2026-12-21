// Loads every QML file and drives the whole window against the fake Core. Any QML warning (missing property,
// type error, binding loop, failed import) fails the test. Screenshots go to $SY_SCREENSHOT_DIR when set.
#include <QApplication>
#include <QDirIterator>
#include <QFile>
#include <QIcon>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQuickItem>
#include <QQuickStyle>
#include <QTemporaryDir>
#include <QtTest>

#include "app/appcontroller.h"
#include "app/mainwindow.h"
#include "app/terminalslot.h"
#include "testing/fakedaemon.h"

using namespace sy;

// Every item below `root`, following the visual tree (findChildren only follows QObject parents).
static QList<QQuickItem *> visualItems(QQuickItem *root)
{
    QList<QQuickItem *> out;
    for (auto *child : root->childItems()) { out << child; out << visualItems(child); }
    return out;
}

static QStringList g_qmlWarnings;
static QtMessageHandler g_previous = nullptr;
static void captureQmlWarnings(QtMsgType type, const QMessageLogContext &ctx, const QString &msg)
{
    if ((type == QtWarningMsg || type == QtCriticalMsg || type == QtFatalMsg)
        && (msg.contains(".qml") || msg.contains("qrc:/") || QByteArray(ctx.category).startsWith("qt.qml")))
        g_qmlWarnings << msg;
    if (g_previous) g_previous(type, ctx, msg);
}

class FakeAuthenticator : public AdminAuthenticator {
public:
    void authenticate(Done done) override { done(true, {}); }
};

struct Harness {
    QTemporaryDir dir;
    FakeServer server{dir.filePath("core.sock")};
    FakeDaemon daemon{server};
    FakeAuthenticator auth;
    AppController controller;
    std::unique_ptr<MainWindow> window;
    explicit Harness(bool seed = true, bool listen = true)
    {
        if (seed) daemon.seedDemo();
        daemon.attachArgv = {"sh", "-c", "printf '\\033[1;38;5;208m* Claude Code\\033[0m  fake terminal for the layout check\\n\\n> ' ; exec sleep 100000"};
        if (listen) server.listen();
        controller.setAuthenticator(&auth);
        controller.client()->setReconnectDelays(50, 200);
        window = std::make_unique<MainWindow>(&controller, &auth);
        window->resize(1360, 860);
        window->show();
        controller.connectToCore(server.socketPath());
    }
    bool waitConnected() { return QTest::qWaitFor([&] { return controller.connectionState() == "connected" && (controller.agentCount() > 0 || daemon.sessions.isEmpty()); }, 5000); }
    QQuickItem *mainView() { return window->quickWidget()->rootObject()->findChild<QQuickItem *>("mainView"); }
    void settle(int ms = 250) { QTest::qWait(ms); }
    void shot(const QString &name)
    {
        const QString dir = qEnvironmentVariable("SY_SCREENSHOT_DIR");
        settle(150);
        if (dir.isEmpty()) return;
        QDir().mkpath(dir);
        QVERIFY2(window->grab().save(dir + "/" + name + ".png"), qPrintable(name));
    }
    void openSettings(const QString &name) { QMetaObject::invokeMethod(mainView(), "openSettings", Q_ARG(QVariant, name)); settle(); }
    void closeSheets() { QMetaObject::invokeMethod(mainView(), "closeSheets"); settle(300); }
    void newAgent() { QMetaObject::invokeMethod(mainView(), "newAgent", Q_ARG(QVariant, QVariant())); settle(500); }
};

class TstQml : public QObject {
    Q_OBJECT
private slots:
    void initTestCase()
    {
        registerSwitchyardQmlTypes();
        g_previous = qInstallMessageHandler(captureQmlWarnings);
    }
    void init() { g_qmlWarnings.clear(); }

    void everyQmlFileCompiles()
    {
        QQmlEngine engine;
        int count = 0;
        QDirIterator it(":/qt/qml/Switchyard", {"*.qml"}, QDir::Files);
        while (it.hasNext()) {
            const QString path = it.next();
            if (path.endsWith("Brand.qml")) continue; // singleton, instantiated by the files that use it
            QQmlComponent component(&engine, QUrl("qrc" + path));
            QVERIFY2(component.status() == QQmlComponent::Ready, qPrintable(path + ": " + component.errorString()));
            ++count;
        }
        QVERIFY(count >= 30);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void connectedTourHasNoQmlWarnings()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.settle(400);
        s.shot("01-inbox");

        // Agent screens, one per tab.
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 8000));
        s.shot("02-agent-terminal");
        for (const char *tab : {"brief", "plan", "diff", "approvals", "rules", "info"}) {
            s.controller.openAgent("s1", tab);
            s.settle(400);
            s.shot(QString("03-agent-%1").arg(tab));
        }
        s.controller.openAgent("s2", "terminal"); // waiting on an approval: banner above the terminal
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s2"); }, 8000));
        s.shot("04-agent-approval-banner");
        s.controller.openAgent("s1", "terminal"); // plan ready banner
        s.settle(600);
        s.shot("05-agent-plan-banner");
        s.controller.openAgent("s4", "terminal"); // scratch agent: Graduate and Finish & discard
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s4"); }, 8000));
        s.shot("06-agent-scratch");
        s.controller.openAgent("s7", "terminal"); // failed
        s.settle(600);
        s.shot("07-agent-failed");

        // Sheets and settings.
        s.controller.showInbox();
        s.newAgent();
        s.shot("08-new-agent-sheet");
        QMetaObject::invokeMethod(s.mainView(), "newAgent", Q_ARG(QVariant, s.controller.inboxItem("i1")));
        s.settle(500);
        s.shot("09-send-to-agent-sheet");
        s.closeSheets();
        for (const char *section : {"general", "sources", "agents", "policies", "credentials", "hosts", "finish", "obsidian"}) {
            s.openSettings(section);
            s.shot(QString("10-settings-%1").arg(section));
        }
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void policiesEditorShowsEveryCapabilityWithModeAndApprovable()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QVERIFY(QTest::qWaitFor([&] { return !s.controller.policyNames().isEmpty(); }, 3000));
        s.openSettings("policies");
        s.settle(400);
        auto *root = s.window->quickWidget()->rootObject();
        int modes = 0, approvables = 0;
        bool tamperRow = false;
        for (auto *item : visualItems(root)) {
            if (!item->isVisible()) continue;
            if (item->property("text").toString() == "Tamper with guardrails") tamperRow = true;
            const QString name = item->property("accessibleName").toString();
            if (item->property("currentText").isValid() && item->property("model").toStringList() == QStringList({"allow", "ask", "block"})) ++modes;
            if (item->property("checked").isValid() && item->property("checkable").toBool() && item->property("text").toString().isEmpty() && item->property("tristate").isValid()) ++approvables;
        }
        QVERIFY2(tamperRow, "Tamper with guardrails row is missing");
        QCOMPARE(modes, int(allWireValues<Capability>().size()));
        QVERIFY2(approvables >= int(allWireValues<Capability>().size()), qPrintable(QString::number(approvables)));
        s.shot("10-settings-policies-check");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void terminalTakesMostOfTheWindowAndSurvivesSwitchingAgents()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3") && s.window->terminalHost()->isVisible(); }, 8000));
        const QRect t = s.window->terminalHost()->geometry();
        const QSize w = s.window->quickWidget()->size();
        QVERIFY2(t.height() > w.height() * 0.7, qPrintable(QString("terminal %1x%2 in window %3x%4").arg(t.width()).arg(t.height()).arg(w.width()).arg(w.height())));
        QVERIFY(t.width() > w.width() * 0.75);
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->processId("s3") > 0; }, 5000));
        const int pid = s.window->terminalHost()->processId("s3");

        s.controller.openAgent("s4", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s4") && s.window->terminalHost()->currentAgent() == "s4"; }, 8000));
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->currentAgent() == "s3"; }, 3000));
        QCOMPARE(s.window->terminalHost()->processId("s3"), pid);
        QVERIFY(s.window->terminalHost()->isProcessAlive("s3"));
        QVERIFY(s.window->terminalHost()->isProcessAlive("s4"));
        QCOMPARE(s.server.countOf("sessions.attach_command"), 2); // each agent attached once, not on every switch

        // Another tab hides the terminal widget but keeps it running.
        s.controller.openAgent("s3", "info");
        QVERIFY(QTest::qWaitFor([&] { return !s.window->terminalHost()->isVisible(); }, 3000));
        QVERIFY(s.window->terminalHost()->isProcessAlive("s3"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anOpenDialogHidesTheTerminalWidgetWithoutClosingIt()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->isVisible(); }, 8000));
        s.newAgent();
        QVERIFY(!s.window->terminalHost()->isVisible());
        QVERIFY(s.window->terminalHost()->isProcessAlive("s3"));
    }

    void disconnectedStateOffersAWorkingStartCoreButton()
    {
        Harness s(false, false); // no daemon listening
        s.controller.setCoreStartCommand({"sh", "-c", "echo 'Failed to connect to bus: No medium found' >&2; exit 1"});
        QVERIFY(QTest::qWaitFor([&] { return s.controller.connectionState() != "connected" && !s.controller.connectionError().isEmpty(); }, 3000));
        s.settle(300);
        auto *pane = s.window->quickWidget()->rootObject()->findChild<QQuickItem *>("disconnectedPane");
        QVERIFY(pane && pane->isVisible());
        s.shot("11-disconnected");
        auto *button = s.window->quickWidget()->rootObject()->findChild<QQuickItem *>("startCoreButton");
        QVERIFY(button && button->isVisible() && button->isEnabled());
        QMetaObject::invokeMethod(button, "clicked");
        QVERIFY(QTest::qWaitFor([&] { return !s.controller.coreStartError().isEmpty(); }, 3000));
        QVERIFY(s.controller.coreStartError().contains("No medium found"));
        s.settle(300);
        auto *message = s.window->quickWidget()->rootObject()->findChild<QQuickItem *>("coreStartError");
        QVERIFY(message && message->isVisible());
        s.shot("12-disconnected-start-failed");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void emptyStatesAreShownWhenCoreHasNothing()
    {
        Harness s(false, true);
        s.daemon.settings.enabledSources.clear();
        QVERIFY(s.waitConnected());
        s.settle(400);
        s.shot("13-empty-inbox-no-sources");
        s.openSettings("agents");
        s.shot("14-empty-repos");
        s.openSettings("policies");
        s.shot("15-policies-empty-pick");
        s.daemon.settings.enabledSources = {SourceKind::Jira};
        s.controller.refreshAll();
        s.controller.showInbox();
        s.settle(500);
        QMetaObject::invokeMethod(s.mainView(), "openInbox");
        s.settle(300);
        s.shot("16-empty-inbox");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void loadErrorsAreShownNotSwallowed()
    {
        Harness s;
        s.server.setHandler("inbox.list", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "jira token rejected"); });
        QVERIFY(s.waitConnected());
        s.settle(400);
        s.shot("17-inbox-error");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void connectorTokenFieldIsMaskedAndClearedAfterSaving()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        auto *root = s.window->quickWidget()->rootObject();
        QQuickItem *field = nullptr;
        for (auto *item : visualItems(root)) {
            if (item->property("echoMode").isValid() && item->property("placeholderText").toString() == "Paste a new token") { field = item; break; }
        }
        QVERIFY(field);
        QCOMPARE(field->property("echoMode").toInt(), 2); // TextInput.Password
        field->setProperty("text", "super-secret-token");
        // find the Save token button next to it and click it
        QQuickItem *save = nullptr;
        for (auto *item : field->parentItem()->childItems())
            if (item->property("text").toString() == "Save token") save = item;
        QVERIFY(save);
        QMetaObject::invokeMethod(save, "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.receivedTokens.value("jira") == "super-secret-token"; }, 3000));
        QVERIFY(field->property("text").toString().isEmpty());
    }
};

int main(int argc, char **argv)
{
    qputenv("QT_QUICK_BACKEND", "software");
    // SY_COLOR_SCHEME=light|dark: apply the real Breeze colour scheme and icon theme the way a Plasma session
    // would, so screenshots show what users see. The offscreen platform ships neither.
    QTemporaryDir config;
    const QString scheme = qEnvironmentVariable("SY_COLOR_SCHEME", "light");
    const QString schemeFile = QStringLiteral("/usr/share/color-schemes/") + (scheme == "dark" ? "BreezeDark" : "BreezeLight") + ".colors";
    if (QFile colors(schemeFile); colors.open(QIODevice::ReadOnly)) {
        QFile out(config.filePath("kdeglobals"));
        if (out.open(QIODevice::WriteOnly)) {
            out.write(QByteArray("[General]\nColorScheme=") + (scheme == "dark" ? "BreezeDark" : "BreezeLight") + "\n[Icons]\nTheme="
                      + (scheme == "dark" ? "breeze-dark" : "breeze") + "\n\n" + colors.readAll());
        }
        qputenv("XDG_CONFIG_HOME", config.path().toUtf8());
    }
    QApplication app(argc, argv);
    QIcon::setThemeSearchPaths({QStringLiteral("/usr/share/icons")});
    QIcon::setThemeName(scheme == "dark" ? "breeze-dark" : "breeze");
    QFont font("Noto Sans", 10);
    QApplication::setFont(font);
    QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));
    TstQml test;
    return QTest::qExec(&test, argc, argv);
}
#include "tst_qml.moc"
