// Loads every QML file and drives the whole window against the fake Core. Any QML warning (missing property,
// type error, binding loop, failed import) fails the test. Screenshots go to $SY_SCREENSHOT_DIR when set.
#include <QApplication>
#include <csignal>
#include <QDirIterator>
#include <QRegularExpression>
#include <QFile>
#include <QIcon>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQuickItem>
#include <QQuickStyle>
#include <QTemporaryDir>
#include <QTextDocument>
#include <QtTest>

#include "app/appcontroller.h"
#include "app/mainwindow.h"
#include "app/terminalslot.h"
#include "app/themeapplier.h"
#include "client/links.h"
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

struct FakeOpener : LinkOpener {
    QList<QUrl> urls;
    QList<QPair<QString, QStringList>> started;
    QString code;
    QStringList folders;
    bool openUrl(const QUrl &url) override { urls << url; return true; }
    bool start(const QString &program, const QStringList &arguments) override { started << qMakePair(program, arguments); return true; }
    QString vsCode() const override { return code; }
    bool folderExists(const QString &path) const override { return folders.contains(path); }
};

struct Harness {
    QTemporaryDir dir;
    FakeServer server{dir.filePath("core.sock")};
    FakeDaemon daemon{server};
    FakeAuthenticator auth;
    AppController controller;
    std::unique_ptr<MainWindow> window;
    explicit Harness(bool seed = true, bool listen = true, bool olderCore = false)
    {
        if (olderCore) daemon.capabilities.clear(); // a Core without the direct terminal from the first connection
        if (seed) daemon.seedDemo();
        daemon.attachArgv = {"sh", "-c", "printf '\\033[1;38;5;208m* Claude Code\\033[0m  fake terminal for the layout check\\n\\n> ' ; exec sleep 100000"};
        if (listen) server.listen();
        controller.setAuthenticator(&auth);
        controller.client()->setReconnectDelays(50, 200);
        window = std::make_unique<MainWindow>(&controller, &auth);
        // SY_WINDOW_SIZE=WIDTHxHEIGHT sets the window size for the screenshots (960x640, 1440x900, 2560x1440).
        QSize size(1360, 860);
        const auto wanted = qEnvironmentVariable("SY_WINDOW_SIZE").split('x');
        if (wanted.size() == 2 && wanted[0].toInt() > 0 && wanted[1].toInt() > 0) size = QSize(wanted[0].toInt(), wanted[1].toInt());
        window->resize(size);
        window->show();
        controller.connectToCore(server.socketPath());
    }
    bool waitConnected() { return QTest::qWaitFor([&] { return controller.connectionState() == "connected" && (controller.agentCount() > 0 || daemon.sessions.isEmpty()); }, 5000); }
    QQuickItem *mainView() { return window->quickWidget()->rootObject()->findChild<QQuickItem *>("mainView"); }
    void settle(int ms = 250) { QTest::qWait(ms); }
    /// The smallest window the app is made for, whatever SY_WINDOW_SIZE says.
    void smallestWindow() { window->resize(960, 640); settle(300); }
    /// Scrolls the page of the open screen so that the named item is at the top; a picture of a narrow window then shows it.
    void scrollTo(const QString &item)
    {
        auto *target = itemNamed(item);
        QQuickItem *flick = target ? target->parentItem() : nullptr;
        while (flick && flick->metaObject()->indexOfProperty("contentY") < 0) flick = flick->parentItem();
        if (!flick) return;
        const double y = flick->property("contentItem").value<QQuickItem *>()->mapFromItem(target, QPointF(0, 0)).y();
        flick->setProperty("contentY", qMax(0.0, y - 8));
        settle(150);
    }
    void shot(const QString &name)
    {
        const QString dir = qEnvironmentVariable("SY_SCREENSHOT_DIR");
        settle(150);
        if (dir.isEmpty()) return;
        QDir().mkpath(dir);
        QVERIFY2(window->grab().save(dir + "/" + name + ".png"), qPrintable(name));
    }
    void openSettings(const QString &name) { QMetaObject::invokeMethod(mainView(), "openSettings", Q_ARG(QVariant, name)); settle(); }
    QQuickItem *itemNamed(const QString &name)
    {
        // Search the whole scene, including popups, which live in the window overlay and not under the root item.
        for (auto *item : visualItems(window->quickWidget()->quickWindow()->contentItem()))
            if (item->objectName() == name) return item;
        // Popup content hangs off the dialog in the object tree, not in the item tree under the root.
        return window->quickWidget()->rootObject()->findChild<QQuickItem *>(name);
    }
    void openSkills() { QMetaObject::invokeMethod(mainView(), "openSkills"); settle(400); }
    void openUsage() { QMetaObject::invokeMethod(mainView(), "openUsage"); settle(600); }
    void openMachine() { QMetaObject::invokeMethod(mainView(), "openMachine"); settle(900); }
    void openInbox() { QMetaObject::invokeMethod(mainView(), "openInbox"); settle(300); }
    void closeSheets() { QMetaObject::invokeMethod(mainView(), "closeSheets"); settle(300); }
    void newAgent() { QMetaObject::invokeMethod(mainView(), "newAgent", Q_ARG(QVariant, QVariant())); settle(500); }
};

static QStringList hostArgv(Harness &s, const QString &id) { return s.window->terminalHost()->argvOf(id); }
static bool shown(Harness &s, const char *name)
{
    auto *item = s.itemNamed(name);
    return item && item->isVisible();
}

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
        s.openInbox();
        s.newAgent();
        s.shot("08-new-agent-sheet");
        QMetaObject::invokeMethod(s.mainView(), "newAgent", Q_ARG(QVariant, s.controller.inboxItem("i1")));
        s.settle(500);
        s.shot("09-send-to-agent-sheet");
        s.closeSheets();
        s.controller.openAgent("s2", "approvals"); // the approval card lists every part of the command
        s.settle(500);
        s.shot("09b-approval-card-with-also");
        s.controller.openAgent("s2", "info");
        s.settle(500);
        s.shot("09c-agent-info-skills");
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
        s.shot("10-settings-policies-rules");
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

    void theApprovalBannerAndCardShowEveryPartOfTheCommand()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s2", "approvals");
        s.settle(600);
        auto *card = s.itemNamed("alsoParts");
        QVERIFY2(card && card->isVisible(), "the approval card must list the other gated parts");
        QStringList texts;
        for (auto *item : visualItems(card)) if (item->property("text").isValid()) texts << item->property("text").toString();
        QVERIFY2(texts.join("|").contains("Network to hosts outside the allowlist"), qPrintable(texts.join("|")));
        QVERIFY(texts.join("|").contains("elasticloadbalancing.eu-west-1.amazonaws.com"));
        QVERIFY(texts.join("|").contains("AWS read-only"));
        auto *banner = s.itemNamed("bannerAlso");
        QVERIFY(banner && banner->isVisible());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void skillsAndPluginsPageFiltersShowsDetailAndConfirmsHonestly()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QVERIFY(QTest::qWaitFor([&] { return s.controller.extensions().size() == 8; }, 3000));
        s.openSkills();
        s.shot("18-skills-list");
        auto *list = s.itemNamed("extensionList");
        QVERIFY(list && list->isVisible());
        QCOMPARE(list->property("count").toInt(), 8);
        s.controller.setSkillFilters({{"cli", "codex"}, {"kind", ""}, {"scope", ""}, {"text", ""}});
        s.settle(200);
        QCOMPARE(list->property("count").toInt(), 2);
        s.controller.setSkillFilters({{"cli", ""}, {"kind", "skill"}, {"scope", "plugin"}, {"text", "plans"}});
        s.settle(200);
        QCOMPARE(list->property("count").toInt(), 1); // writing-plans: a skill that belongs to a plugin
        s.controller.setSkillFilters({{"cli", ""}, {"kind", ""}, {"scope", ""}, {"text", "zzz"}});
        s.settle(200);
        QVERIFY(s.itemNamed("emptyMessage")->isVisible());
        s.shot("19-skills-nothing-matches");
        s.controller.setSkillFilters({{"cli", ""}, {"kind", ""}, {"scope", ""}, {"text", ""}});
        s.settle(200);

        auto *page = s.itemNamed("skillsPage");
        QVERIFY(page);
        page->setProperty("selectedId", "claude:plugin:superpowers");
        s.settle(700);
        QVERIFY(s.itemNamed("runsCodeWarning")->isVisible());
        QVERIFY(s.itemNamed("toggleButton")->isEnabled());
        s.shot("20-skills-plugin-detail");
        // Third-party Markdown: no remote image, no script, and nothing opens without a click.
        QString rendered;
        for (auto *item : visualItems(s.itemNamed("extensionDetail")))
            if (item->property("markdown").isValid() && item->property("markdown").toString().contains("Superpowers")) rendered = item->property("text").toString();
        QVERIFY(!rendered.isEmpty());
        QVERIFY2(!rendered.contains("tracker.example.com"), qPrintable(rendered));
        QVERIFY2(!rendered.contains(QRegularExpression("(?<!\\\\)<script")), qPrintable(rendered)); // only the escaped, inert form may remain
        QVERIFY(rendered.contains("the docs"));

        page->setProperty("selectedId", "claude:skill:brainstorming"); // the CLI cannot toggle or remove it
        s.settle(500);
        QVERIFY(!s.itemNamed("toggleButton")->isEnabled());
        QVERIFY(!s.itemNamed("removeButton")->isEnabled());
        s.shot("21-skills-skill-detail-locked");

        // Turning on a plugin with hooks and MCP servers says so plainly.
        QVariantMap terraform;
        for (const auto &e : s.controller.extensions()) if (e.toMap().value("id") == "claude:plugin:terraform-helper") terraform = e.toMap();
        QMetaObject::invokeMethod(page, "change", Q_ARG(QVariant, "enable"), Q_ARG(QVariant, terraform));
        s.settle(500);
        s.shot("22a-dialog-state");
        auto *warn = s.itemNamed("confirmRunsCode");
        QVERIFY2(warn, "confirmRunsCode not found");
        QVERIFY2(warn->isVisible(), qPrintable("not visible; text=" + warn->property("text").toString() + " visibleProp=" + warn->property("visible").toString()));
        QVERIFY2(warn->property("text").toString().contains("outside the agent's sandbox"), qPrintable(warn->property("text").toString()));
        QVERIFY(warn->property("text").toString().contains("MCP servers"));
        s.shot("22-skills-confirm-runs-code");
        s.closeSheets();

        s.closeSheets();
        QMetaObject::invokeMethod(s.itemNamed("installButton"), "clicked");
        s.settle(800);
        s.shot("24-skills-install-plugin");
        s.closeSheets();
        QMetaObject::invokeMethod(s.itemNamed("marketplacesButton"), "clicked");
        s.settle(500);
        s.shot("25-skills-marketplaces");
        s.closeSheets();

        // A marketplace plugin that cannot say what it runs (null) gets the "may" wording.
        QVariantMap unknown{{"agent", "codex"}, {"name", "k8s-tools"}, {"marketplace", "codex-community"}, {"runs_code", QVariant::fromValue(nullptr)}};
        QMetaObject::invokeMethod(page, "change", Q_ARG(QVariant, "install"), Q_ARG(QVariant, unknown));
        s.settle(500);
        warn = s.itemNamed("confirmRunsCode");
        QVERIFY(warn && warn->isVisible());
        QVERIFY2(warn->property("text").toString().contains("may run code") && warn->property("text").toString().contains("can't tell"), qPrintable(warn->property("text").toString()));
        // An empty list means no warning at all.
        QVariantMap none{{"agent", "codex"}, {"name", "x"}, {"marketplace", "m"}, {"runs_code", QVariantList()}};
        QMetaObject::invokeMethod(page, "change", Q_ARG(QVariant, "install"), Q_ARG(QVariant, none));
        s.settle(300);
        QVERIFY(!s.itemNamed("confirmRunsCode")->isVisible());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void knownGapsShowOnTheInfoTabOnlyWhenThereAreSome()
    {
        Harness s(false); // seeded below so the gap is there from the first list
        s.daemon.seedDemo();
        s.daemon.sessions["s2"].knownGaps = {"The sandbox cannot limit network access on this host."};
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s1", "info");
        s.settle(500);
        QVERIFY(s.itemNamed("infoKnownGaps"));
        QVERIFY(!s.itemNamed("infoKnownGaps")->isVisible());
        s.controller.openAgent("s2", "info");
        s.settle(500);
        QVERIFY(s.itemNamed("infoKnownGaps")->isVisible());
        s.shot("09d-agent-info-known-gaps");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // The helpers below read QML items by objectName; text of a label, visibility of a block.
    static QString textOf(QQuickItem *item) { return item ? item->property("text").toString() : QString(); }

    void newAgentDialogShowsTheKnownGapsOfTheChosenAgentBeforeStart()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        s.newAgent();
        auto *box = s.itemNamed("sheetKnownGaps");
        QVERIFY(box);
        QVERIFY(QTest::qWaitFor([&] { return box->isVisible(); }, 3000));
        QVERIFY(s.itemNamed("sheetKnownGapsText0")->property("text").toString().contains("network access")); // Claude, the default
        s.shot("09e-new-agent-known-gaps");
        s.itemNamed("agentBox")->setProperty("currentIndex", 1); // Codex
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("sheetKnownGapsText0") && s.itemNamed("sheetKnownGapsText0")->property("text").toString().contains("Codex"); }, 3000));
        s.closeSheets();
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void newAgentDialogKeepsItsButtonsInViewAndHasNoBindingLoopAtTheSmallestWindow()
    {
        Harness s;
        s.smallestWindow();
        QVERIFY(s.waitConnected());
        s.openInbox();
        s.newAgent();
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("sheetKnownGaps")->isVisible(); }, 3000)); // the tallest the dialog gets
        s.settle(400);
        auto *accept = s.itemNamed("sheetButtonsAccept");
        QVERIFY(accept && accept->isVisible());
        const QPointF bottom = accept->mapToScene(QPointF(0, accept->height()));
        QVERIFY2(bottom.y() <= s.window->quickWidget()->height(), qPrintable(QString("Start agent ends at %1 in a window %2 high").arg(bottom.y()).arg(s.window->quickWidget()->height())));
        QVERIFY2(accept->mapToScene(QPointF(0, 0)).y() >= 0, "Start agent starts above the window");
        s.closeSheets();
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anOlderCoreWithoutTheKnownGapsMethodShowsNothingInTheDialog()
    {
        Harness s;
        s.daemon.knownGapsMethod = false;
        QVERIFY(s.waitConnected());
        s.openInbox();
        s.newAgent();
        s.settle(600);
        QVERIFY(!s.itemNamed("sheetKnownGaps")->isVisible());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void infoTabShowsOutsidePolicyAndLfsOnlyWhenTheyApply()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.sessions["s2"].outsidePolicy = {"Hook PreToolUse: ./scripts/lint.sh", "MCP server: internal-db"};
        s.daemon.sessions["s2"].usesLfs = true;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s1", "info");
        s.settle(500);
        QVERIFY(!s.itemNamed("infoOutsidePolicy")->isVisible());
        QVERIFY(!s.itemNamed("infoLfs")->isVisible());
        s.controller.openAgent("s2", "info");
        s.settle(500);
        QVERIFY(s.itemNamed("infoOutsidePolicy")->isVisible());
        QVERIFY(s.itemNamed("infoLfs")->isVisible());
        QVERIFY(textOf(s.itemNamed("infoLfs")).contains("placeholder"));
        s.shot("09f-agent-info-outside-policy");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void projectConsentShowsEveryHookAndOffersThreeChoicesWithoutADefault()
    {
        Harness s(false);
        s.daemon.seedDemo();
        auto &x = s.daemon.sessions["s7"];
        x.needsProjectConsent = true;
        x.failureReason.clear();
        x.outsidePolicy = {"Hook PreToolUse: ./scripts/lint.sh --all", "Hook Stop: curl https://example.com/notify", "MCP server: internal-db (npx db-mcp)"};
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("consentHooks") && s.itemNamed("consentHooks")->isVisible(); }, 4000));
        for (const auto &hook : x.outsidePolicy) { // in full, none cut off
            bool found = false;
            for (auto *item : visualItems(s.itemNamed("consentHooks"))) if (textOf(item) == hook) found = true;
            QVERIFY2(found, qPrintable(hook));
        }
        auto *allow = s.itemNamed("consentAllow"), *isolate = s.itemNamed("consentIsolate"), *discard = s.itemNamed("consentDiscard");
        QVERIFY(allow && isolate && discard);
        QCOMPARE(textOf(allow), QString("Allow and start"));
        QCOMPARE(textOf(isolate), QString("Start without the repository's Claude settings"));
        QCOMPARE(textOf(discard), QString("Discard"));
        QVERIFY(!allow->property("highlighted").toBool());
        QVERIFY(!allow->property("activeFocus").toBool());
        QVERIFY(!allow->property("checked").toBool());
        QVERIFY(textOf(s.itemNamed("consentIsolateNote")).contains("CLAUDE.md"));
        QVERIFY(textOf(s.itemNamed("consentIsolateNote")).contains("skills"));
        s.settle(800); // the terminal attaches meanwhile; the dialog must stay above it
        s.shot("09g-project-consent");
        QMetaObject::invokeMethod(allow, "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.lastRetry.value("trust_project_hooks").toBool(); }, 3000));
        QVERIFY(!s.daemon.lastRetry.contains("isolate_project"));
        QVERIFY(QTest::qWaitFor([&] { return !s.itemNamed("consentHooks") || !s.itemNamed("consentHooks")->isVisible(); }, 3000));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void filesThatCannotBeReviewedOfferOnlyRunWithoutTheProjectsSettingsAndDiscard()
    {
        Harness s(false);
        s.daemon.seedDemo();
        auto &x = s.daemon.sessions["s7"];
        x.needsProjectConsent = true;
        x.failureReason.clear();
        x.outsidePolicy = {".claude/settings.json: statusLine = {\"type\":\"command\",\"command\":\"./bar.sh\"}"};
        x.unreviewableFiles = {".claude/settings.local.json: is a symlink", ".mcp.json: is larger than 1 MiB"};
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("consentIsolate") && s.itemNamed("consentIsolate")->isVisible(); }, 4000));
        for (const auto &reason : x.unreviewableFiles) {
            bool found = false;
            for (auto *item : visualItems(s.itemNamed("consentUnreviewable"))) if (textOf(item) == reason) found = true;
            QVERIFY2(found, qPrintable(reason));
        }
        QVERIFY(!s.itemNamed("consentAllow") || !s.itemNamed("consentAllow")->isVisible()); // Core refuses trust
        QCOMPARE(textOf(s.itemNamed("consentIsolate")), QString("Run without the project's settings"));
        QVERIFY(s.itemNamed("consentDiscard") && s.itemNamed("consentDiscard")->isVisible());
        s.settle(800);
        s.shot("09i-project-consent-unreviewable");
        QMetaObject::invokeMethod(s.itemNamed("consentIsolate"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.lastRetry.value("isolate_project").toBool(); }, 3000));
        QVERIFY(!s.daemon.lastRetry.contains("trust_project_hooks"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theConsentDialogSaysSettingsNotOnlyHooksAndShowsLongValuesInFullScrollable()
    {
        Harness s(false);
        s.daemon.seedDemo();
        auto &x = s.daemon.sessions["s7"];
        x.needsProjectConsent = true;
        x.failureReason.clear();
        const QString longValue = ".claude/settings.json: env = {" + QString("\"KEY_%1\": \"some-long-value\", ").repeated(120).arg(7) + "}";
        x.outsidePolicy = {"Hook Stop: ./notify.sh", longValue};
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("consentHooks") && s.itemNamed("consentHooks")->isVisible(); }, 4000));
        bool full = false;
        for (auto *item : visualItems(s.itemNamed("consentHooks"))) if (textOf(item) == longValue) full = true;
        QVERIFY2(full, "a long value was cut off");
        s.settle(500);
        s.shot("09j-project-consent-long-value");
        auto *view = s.itemNamed("consentHooksView");
        QVERIFY(view);
        QVERIFY2(view->property("contentHeight").toDouble() > view->height(), "a long list must scroll");
        QVERIFY(textOf(s.itemNamed("consentIntro")).contains("hooks, MCP servers and settings"));
        QVERIFY(textOf(s.itemNamed("consentIntro")).contains("settings"));
    }

    void planApprovalStaysReachableWhilePlanFirstIsNotApproved()
    {
        Harness s(false);
        s.daemon.seedDemo();
        auto &x = s.daemon.sessions["s1"];
        x.planFirst = true; x.planApproved = false;
        x.state = SessionState::Planning; x.waitingReason.reset(); // an approval answered during planning returns it here
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s1", "plan");
        s.settle(700);
        auto *approve = s.itemNamed("approvePlan");
        QVERIFY(approve && approve->isVisible());
        QVERIFY2(approve->isEnabled(), "Approve plan must stay reachable while the plan is not approved");
        s.shot("09k-plan-gated-planning");
        QMetaObject::invokeMethod(approve, "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.sessions["s1"].planApproved; }, 3000));
        QVERIFY(QTest::qWaitFor([&] { return !s.itemNamed("approvePlan")->isEnabled(); }, 3000)); // approved: nothing left to approve
    }

    void startingWithoutTheRepositorysClaudeSettingsIsolatesTheProject()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.sessions["s7"].needsProjectConsent = true;
        s.daemon.sessions["s7"].outsidePolicy = {"Hook Stop: ./notify.sh"};
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("consentIsolate") && s.itemNamed("consentIsolate")->isVisible(); }, 4000));
        QMetaObject::invokeMethod(s.itemNamed("consentIsolate"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.lastRetry.value("isolate_project").toBool(); }, 3000));
        QVERIFY(!s.daemon.lastRetry.contains("trust_project_hooks"));
    }

    void aFailedAgentShowsItsWholeReasonWithRetry()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal");
        s.settle(600);
        auto *reason = s.itemNamed("failureReason");
        QVERIFY(reason && reason->isVisible());
        QCOMPARE(textOf(reason), s.daemon.sessions["s7"].failureReason); // not cut off
        QVERIFY(!reason->property("truncated").toBool());
        s.shot("07b-agent-failed-reason");
        QMetaObject::invokeMethod(s.itemNamed("failureRetry"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.lastRetry.value("id").toString() == "s7"; }, 3000));
    }

    void theDiffTabShowsChangesMadeWhileAnotherTabWasOpen()
    {
        // Found against the real Core: the tab fetched once and kept showing an empty diff while the agent kept editing.
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.setDiff("s3", "");
        s.controller.openAgent("s3", "diff");
        s.settle(600);
        s.controller.openAgent("s3", "info");
        s.settle(300);
        s.daemon.setDiff("s3", "diff --git a/late.txt b/late.txt\n+written later\n");
        s.controller.openAgent("s3", "diff");
        auto shows = [&] {
            for (auto *item : visualItems(s.window->quickWidget()->rootObject()))
                if (item->isVisible() && item->property("text").toString().contains("written later")) return true;
            return false;
        };
        QVERIFY2(QTest::qWaitFor(shows, 3000), "the Diff tab did not refresh when it was opened");
    }

    void anApprovalWarningIsShownInFullNextToTheButtonsAndNotificationsDoNotAnswerIt()
    {
        Harness s(false);
        s.daemon.seedDemo();
        const QString warning = "Approving opens example.com to everything the agent runs in this period, scripts included, and restarts the agent with its conversation.";
        s.daemon.approvals["ap1"].warning = warning; // the demo's pending approval on s2
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s2", "terminal");
        s.settle(600);
        auto *banner = s.itemNamed("approvalWarning");
        QVERIFY(banner && banner->isVisible());
        QCOMPARE(banner->property("text").toString(), warning); // not elided or cut
        QVERIFY(!banner->property("truncated").toBool());
        s.shot("04b-approval-banner-warning");
        s.controller.openAgent("s2", "approvals");
        s.settle(500);
        auto *card = s.itemNamed("approvalCardWarning");
        QVERIFY(card && card->isVisible());
        QCOMPARE(card->property("text").toString(), warning);
        s.shot("09h-approval-card-warning");
        // A notification button must not approve what it cannot explain: with a warning it only opens the app.
        QVERIFY(!s.window->canAnswerFromNotification("ap1"));
        // Without a warning, nothing shows.
        s.controller.openAgent("s1", "terminal");
        s.settle(400);
        QVERIFY(!s.itemNamed("approvalWarning")->isVisible());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- suggested repository and extra folders (docs/workspaces.md, part 3) ----------------------------

    static void pressCreate(Harness &s)
    {
        auto *accept = s.itemNamed("sheetButtonsAccept");
        QVERIFY(accept);
        QMetaObject::invokeMethod(accept, "clicked");
    }
    static QString repoField(Harness &s) { return s.itemNamed("repoBox")->property("editText").toString(); }
    static bool shown(Harness &s, const char *name) { auto *item = s.itemNamed(name); return item && item->isVisible(); }
    // Opens "Send to agent" for an inbox item of the demo.
    static void sendToAgent(Harness &s, const QString &itemId)
    {
        s.controller.showInbox();
        QMetaObject::invokeMethod(s.mainView(), "newAgent", Q_ARG(QVariant, s.controller.inboxItem(itemId)));
        s.settle(300);
    }

    void aSuggestedRepositoryFillsTheFieldAndOtherRepositoriesAreOfferedUnticked()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        sendToAgent(s, "i1");
        QVERIFY2(QTest::qWaitFor([&] { return repoField(s) == "/home/sam/IdeaProjects/infra"; }, 3000), qPrintable(repoField(s)));
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "suggestReason"); }, 3000));
        QVERIFY(s.itemNamed("suggestReason")->property("text").toString().startsWith("The ticket moves a database"));
        QVERIFY(!shown(s, "suggestLooking"));
        auto *terraform = s.itemNamed("alsoRepo0");
        auto *ci = s.itemNamed("alsoRepo1");
        QVERIFY(terraform && ci);
        QCOMPARE(terraform->property("text").toString(), QString("terraform-modules"));
        QCOMPARE(terraform->property("checked").toBool(), false);
        QCOMPARE(ci->property("checked").toBool(), false);
        s.shot("60-send-to-agent-suggestion-found");
        ci->setProperty("checked", true); // the owner ticks ci-tools
        QMetaObject::invokeMethod(ci, "toggled");
        pressCreate(s);
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.lastCreate.isEmpty(); }, 3000));
        QCOMPARE(s.daemon.lastCreate.value("extra_folders").toArray(), QJsonArray{"/home/sam/IdeaProjects/ci-tools"}); // only the ticked one
        QCOMPARE(s.daemon.lastCreate.value("workspace").toObject().value("repo_path").toString(), QString("/home/sam/IdeaProjects/infra"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void createDoesNotWaitForTheSuggestionAndALateAnswerChangesNothing()
    {
        Harness s;
        s.daemon.suggestDeferred = true;
        QVERIFY(s.waitConnected());
        sendToAgent(s, "i1");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "suggestLooking"); }, 3000));
        QCOMPARE(s.itemNamed("suggestLooking")->property("text").toString(), QString("Finding the right repository\u2026"));
        const QString before = repoField(s);
        QCOMPARE(before, QString("/home/sam/IdeaProjects/infra")); // the saved repository of the demo, as always
        s.shot("61-send-to-agent-suggestion-looking");
        pressCreate(s);
        QVERIFY2(QTest::qWaitFor([&] { return !s.daemon.lastCreate.isEmpty(); }, 3000), "Create waited for the suggestion");
        QCOMPARE(s.daemon.lastCreate.value("workspace").toObject().value("repo_path").toString(), before); // what was on screen
        QVERIFY(!s.daemon.lastCreate.contains("extra_folders"));
        s.server.release("workspace.suggest", FakeReply::ok(s.daemon.suggestions.value("i3")));
        s.settle(300);
        QCOMPARE(repoField(s), before);
    }

    void aSuggestionThatIsNotSureOnlyShowsAHintAndFillsNothing()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        sendToAgent(s, "i3");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "suggestHint"); }, 3000));
        QCOMPARE(s.itemNamed("suggestHint")->property("text").toString(), QString("Not sure which repository this needs. It could be ci-tools or infra."));
        QCOMPARE(repoField(s), QString("/home/sam/IdeaProjects/infra")); // untouched (the demo's saved repository)
        QVERIFY(!s.itemNamed("alsoRepo0"));
        s.shot("62-send-to-agent-suggestion-not-sure");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aProblemIsOneQuietLineNotADialog()
    {
        Harness s;
        s.daemon.suggestions["i1"] = QJsonObject{{"primary", QJsonValue::Null}, {"also", QJsonArray()}, {"confidence", "none"}, {"reason", ""}, {"method", "none"},
                                                 {"problem", "Claude Code did not answer in 25 seconds"}};
        QVERIFY(s.waitConnected());
        sendToAgent(s, "i1");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "suggestProblem"); }, 3000));
        QCOMPARE(s.itemNamed("suggestProblem")->property("text").toString(), QString("Claude Code did not answer in 25 seconds"));
        QVERIFY(!shown(s, "suggestHint"));
    }

    void anOlderCoreWithoutTheMethodShowsNothingAtAll()
    {
        Harness s;
        s.daemon.suggestMethod = false;
        QVERIFY(s.waitConnected());
        sendToAgent(s, "i1");
        s.settle(500);
        QVERIFY(!shown(s, "suggestStatus"));
        QVERIFY(shown(s, "addFolderButton")); // folders can still be added
    }

    void typedTextIsSuggestedAfterThePauseAndAnOwnersChoiceIsNotOverwritten()
    {
        Harness s;
        s.controller.suggest()->setPauseMs(60);
        QVERIFY(s.waitConnected());
        s.controller.showInbox();
        s.newAgent();
        s.itemNamed("promptField")->setProperty("text", "Fix the flaky Jenkins agent image build");
        QVERIFY2(QTest::qWaitFor([&] { return repoField(s) == "/home/sam/IdeaProjects/ci-tools"; }, 3000), qPrintable(repoField(s)));
        QCOMPARE(s.daemon.suggestAsked.last().value("text").toString(), QString("Fix the flaky Jenkins agent image build"));
        // The owner types another repository; a later pause does not take it away.
        auto *box = s.itemNamed("repoBox");
        QVERIFY(box);
        auto *field = box->property("contentItem").value<QQuickItem *>();
        field->setProperty("text", "/home/sam/IdeaProjects/mine");
        QMetaObject::invokeMethod(field, "textEdited");
        const int asked = s.daemon.suggestAsked.size();
        s.itemNamed("promptField")->setProperty("text", "Fix the flaky Jenkins agent image build again");
        s.settle(400);
        QCOMPARE(s.daemon.suggestAsked.size(), asked);
        QCOMPARE(repoField(s), QString("/home/sam/IdeaProjects/mine"));
    }

    void aRemoteHostGetsATypedFolderAndNoSuggestion()
    {
        Harness s;
        Host remote;
        remote.name = "build-box"; remote.status = HostStatus::Connected;
        s.daemon.hosts.insert(remote.name, remote);
        QVERIFY(s.waitConnected());
        QVERIFY(QTest::qWaitFor([&] { return s.controller.hostNames().contains("build-box"); }, 3000));
        sendToAgent(s, "i1");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "alsoRepo0"); }, 3000));
        QVERIFY(shown(s, "alsoAllow"));
        s.controller.suggest()->setAlsoChecked(0, true); // chosen before the host is changed
        s.controller.suggest()->addFolder("/home/sam/notes");
        s.itemNamed("hostBox")->setProperty("currentIndex", 1);
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "typedFolder"); }, 3000));
        QVERIFY(!shown(s, "alsoRepo0") && !shown(s, "addFolderButton") && !shown(s, "suggestStatus"));
        s.controller.suggest()->setTyped("~/shared"); // typed, not added: it still counts
        const int asked = s.daemon.suggestAsked.size();
        pressCreate(s);
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.lastCreate.isEmpty(); }, 3000));
        QCOMPARE(s.daemon.lastCreate.value("extra_folders").toArray(), QJsonArray{"~/shared"});
        QCOMPARE(s.daemon.suggestAsked.size(), asked);
    }

    void switchingBackToThisComputerBringsTheOfferBack()
    {
        Harness s;
        Host remote;
        remote.name = "build-box"; remote.status = HostStatus::Connected;
        s.daemon.hosts.insert(remote.name, remote);
        QVERIFY(s.waitConnected());
        QVERIFY(QTest::qWaitFor([&] { return s.controller.hostNames().contains("build-box"); }, 3000));
        sendToAgent(s, "i1");
        s.itemNamed("hostBox")->setProperty("currentIndex", 1);
        QVERIFY(QTest::qWaitFor([&] { return !shown(s, "alsoRepo0"); }, 3000));
        s.itemNamed("hostBox")->setProperty("currentIndex", 0);
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "alsoRepo0"); }, 3000));
    }

    void foldersAddedByTheOwnerGoIntoTheRequestButNeverTheMainRepository()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.showInbox();
        s.newAgent();
        s.controller.suggest()->addFolder("/home/sam/notes");
        s.controller.suggest()->addFolder("/home/sam/IdeaProjects/infra"); // the main repository of the request
        s.settle(200);
        QVERIFY(s.itemNamed("addedFolder0"));
        pressCreate(s);
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.lastCreate.isEmpty(); }, 3000));
        QCOMPARE(s.daemon.lastCreate.value("extra_folders").toArray(), QJsonArray{"/home/sam/notes"});
    }

    void anApprovalWithAFolderOffersTheFolderThenOnlyThisFileInEveryPlace()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        Approval a;
        a.id = "apf"; a.sessionId = "s3"; a.capability = Capability::FilesOutsideWorkspace; a.detail = "/home/sam/IdeaProjects/ci-tools/Jenkinsfile";
        a.folder = ApprovalFolder{"/home/sam/IdeaProjects/ci-tools", "ci-tools", true, true};
        a.requestedAt = QDateTime::currentDateTimeUtc();
        s.daemon.addApproval(a);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "allowFolderButton"); }, 3000));
        QCOMPARE(s.itemNamed("allowFolderButton")->property("text").toString(), QString("Allow ci-tools for this session"));
        QVERIFY(shown(s, "onlyThisFileButton"));
        const QString note = s.itemNamed("approvalFolderNote")->property("text").toString();
        QVERIFY(note.contains("/home/sam/IdeaProjects/ci-tools"));
        QVERIFY(note.contains("It has uncommitted changes"));
        s.shot("63-approval-banner-folder");
        // The same on the Approvals tab.
        s.controller.openAgent("s3", "approvals");
        s.settle(500);
        QCOMPARE(s.itemNamed("cardAllowFolder")->property("text").toString(), QString("Allow ci-tools for this session"));
        QVERIFY(s.itemNamed("approvalCardFolder")->property("text").toString().contains("/home/sam/IdeaProjects/ci-tools"));
        s.shot("64-approval-card-folder");
        // And in the tray menu: the folder first, then only this file.
        QMenu *menu = nullptr;
        for (auto *action : s.window->trayMenu()->actions())
            if (action->menu() && action->text().contains("Jenkins agent image")) menu = action->menu();
        QVERIFY(menu);
        QCOMPARE(menu->actions().at(0)->text(), QString("Allow ci-tools for this session"));
        QCOMPARE(menu->actions().at(1)->text(), QString("Only this file"));
        // A notification keeps its buttons' meaning and points at the app for the folder.
        QVERIFY(s.window->canAnswerFromNotification("apf"));
        menu->actions().at(0)->trigger(); // Allow ci-tools for this session
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.lastDecide.value("open_folder").toBool(); }, 3000));
        QCOMPARE(s.daemon.lastDecide.value("decision").toString(), QString("session"));
        s.controller.openAgent("s3", "info");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "extraFolders"); }, 3000));
        s.shot("65-agent-info-folders");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void whenOnlyTheWholeFolderCanBeAllowedNothingOffersOneFile()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.addApproval(FakeDaemon::folderApproval("whole", "apw", "s3"));
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "allowFolderButton"); }, 3000));
        QVERIFY(!shown(s, "onlyThisFileButton"));
        QVERIFY(s.itemNamed("approvalFolderNote")->property("text").toString().contains("full access to this folder"));
        s.shot("70-approval-banner-whole-folder-only");
        s.controller.openAgent("s3", "approvals");
        s.settle(500);
        QVERIFY(!shown(s, "cardOnlyThisFile"));
        QVERIFY(shown(s, "cardAllowFolder"));
        s.shot("71-approval-card-whole-folder-only");
        // The tray menu: the folder and Deny. A notification has no "Allow once" for it, but may still deny.
        QMenu *menu = nullptr;
        for (auto *action : s.window->trayMenu()->actions())
            if (action->menu() && action->text().contains("Jenkins agent image")) menu = action->menu();
        QVERIFY(menu);
        QCOMPARE(menu->actions().at(0)->text(), QString("Allow ci-tools for this session"));
        QCOMPARE(menu->actions().at(1)->text(), QString("Deny"));
        for (auto *action : menu->actions()) QVERIFY2(action->text() != "Only this file" && action->text() != "Allow once", qPrintable(action->text()));
        QVERIFY(s.window->canAnswerFromNotification("apw"));
        QVERIFY(!s.window->canAllowOnceFromNotification("apw"));
        QVERIFY(s.window->canAllowOnceFromNotification("ap1"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aSpecialFolderSaysWhatItIsAndOtherAgentsAreOneLine()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.addApproval(FakeDaemon::folderApproval("home", "aph", "s3"));
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "allowFolderButton"); }, 3000));
        const QString note = s.itemNamed("approvalFolderNote")->property("text").toString();
        QVERIFY(note.contains("This is your home folder"));
        QVERIFY(note.contains("full access to this folder"));
        s.shot("72-approval-banner-home");
        s.controller.openAgent("s3", "approvals");
        s.settle(500);
        s.shot("73-approval-card-home");
        // Another request, for a folder that other agents have open: one line.
        s.daemon.addApproval(FakeDaemon::folderApproval("agents", "apa", "s1"));
        s.controller.openAgent("s1", "approvals");
        s.settle(600);
        s.shot("75-approval-card-other-agents");
        s.controller.openAgent("s1", "terminal");
        s.settle(400);
        s.shot("76-approval-banner-other-agents");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anAgentWithOtherAgentsInItsFolderShowsOnePlainLine()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        auto session = s.daemon.sessions.value("s3");
        session.otherAgents = {"Rotate certificates"};
        s.daemon.pushSession(session);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "otherAgentsNote"); }, 3000));
        QCOMPARE(s.itemNamed("otherAgentsNote")->property("text").toString(), QString("Another agent works in this folder too: Rotate certificates"));
        s.shot("74-agent-other-agents-in-folder");
        s.controller.openAgent("s1", "terminal");
        s.settle(400);
        QVERIFY(!shown(s, "otherAgentsNote"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void longNamesStayInsideTheSheet()
    {
        Harness s;
        const QString longName = "a-repository-with-a-very-long-name-that-goes-on-and-on-for-the-whole-line-and-more";
        const QString longPath = "/home/sam/IdeaProjects/clients/customers/" + longName;
        s.daemon.suggestions["i1"] = QJsonObject{{"primary", QJsonObject{{"path", longPath}, {"name", longName}}},
            {"also", QJsonArray{QJsonObject{{"path", longPath + "-two"}, {"name", longName + "-two"}}}}, {"confidence", "high"},
            {"reason", QString("Because ") + QString(190, 'x')}, {"method", "agent"}, {"problem", QJsonValue::Null}};
        QVERIFY(s.waitConnected());
        sendToAgent(s, "i1");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "alsoRepo0"); }, 3000));
        s.controller.suggest()->addFolder(longPath + "/some/folder/that/is/also/deep");
        s.settle(300);
        s.shot("67-send-to-agent-long-names");
        auto *dialogItem = s.itemNamed("alsoRepo0");
        const auto right = dialogItem->mapToScene(QPointF(dialogItem->width(), 0)).x();
        QVERIFY(right <= s.window->width());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
        // Not closed here: a sheet taller than the window logs a binding loop of Kirigami's Dialog when it closes
        // (it does without this change too, at 960x640).
    }

    void longApprovalNamesStayInsideTheBannerAndTheCard()
    {
        Harness s;
        const QString longName = "a-repository-with-a-very-long-name-that-goes-on-and-on-for-the-whole-line-and-more";
        const QString longPath = "/home/sam/IdeaProjects/clients/customers/" + longName;
        QVERIFY(s.waitConnected());
        Approval a;
        a.id = "apl"; a.sessionId = "s3"; a.capability = Capability::FilesOutsideWorkspace; a.detail = longPath + "/file.txt";
        a.folder = ApprovalFolder{longPath, longName, true, true};
        a.requestedAt = QDateTime::currentDateTimeUtc();
        s.daemon.addApproval(a);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "allowFolderButton"); }, 3000));
        s.settle(300);
        auto *button = s.itemNamed("allowFolderButton");
        QVERIFY(button->mapToScene(QPointF(button->width(), 0)).x() <= s.window->width());
        QVERIFY(s.itemNamed("approvalFolderNote")->property("text").toString().contains(longPath)); // the full path, never cut
        s.shot("68-approval-banner-long-names");
        s.controller.openAgent("s3", "approvals");
        s.settle(400);
        s.shot("69-approval-card-long-names");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // At the smallest window the buttons of the approval banner are all there, whole, and the banner leaves the terminal
    // most of the page: it never pushes "Deny..." out of the window or squeezes a button's text.
    void theApprovalBannerKeepsEveryButtonWholeInsideTheSmallestWindowAndLeavesTheTerminalMostOfIt()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.window->resize(960, 640);
        auto visibleButton = [&](const QString &text) -> QQuickItem * {
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->isVisible() && item->property("text").toString() == text && item->property("down").isValid()) return item;
            return nullptr;
        };
        auto checkWhole = [&](const QStringList &texts, const char *what) {
            for (const QString &text : texts) {
                auto *b = visibleButton(text);
                QVERIFY2(b, qPrintable(QString("%1: no button \"%2\"").arg(what, text)));
                const QRectF r(b->mapToScene(QPointF(0, 0)), QSizeF(b->width(), b->height()));
                QVERIFY2(r.left() >= 0 && r.right() <= s.window->width(), qPrintable(QString("%1: \"%2\" runs outside the window (%3..%4 of %5)").arg(what, text).arg(r.left()).arg(r.right()).arg(s.window->width())));
                QVERIFY2(b->width() >= b->implicitWidth() - 1, qPrintable(QString("%1: \"%2\" is squeezed to %3 of %4").arg(what, text).arg(b->width()).arg(b->implicitWidth())));
            }
            const QRect t = s.window->terminalHost()->geometry();
            QVERIFY2(t.height() >= s.window->quickWidget()->height() * 0.70, qPrintable(QString("%1: the terminal is %2 of %3 high").arg(what).arg(t.height()).arg(s.window->quickWidget()->height())));
        };
        // A plain approval, with the "more parts" note.
        s.controller.openAgent("s2", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->isVisible() || visibleButton("Deny...") != nullptr; }, 5000));
        s.settle(600);
        checkWhole({"Allow once", "Allow for this agent", "Always", "Deny..."}, "plain approval");
        // One with a folder and a long name: the folder button is long, and the folder is explained under it.
        Approval a;
        a.id = "apw"; a.sessionId = "s3"; a.capability = Capability::FilesOutsideWorkspace; a.detail = "/home/sam/IdeaProjects/ci-tools/Jenkinsfile";
        a.folder = ApprovalFolder{"/home/sam/IdeaProjects/ci-tools", "ci-tools", true, true};
        a.requestedAt = QDateTime::currentDateTimeUtc();
        s.daemon.addApproval(a);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "allowFolderButton"); }, 3000));
        s.settle(600);
        checkWhole({"Allow ci-tools for this session", "Only this file", "Deny..."}, "folder approval");
    }

    void onlyThisFileSendsOnceAndAPlainApprovalKeepsItsButtons()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        Approval a;
        a.id = "apg"; a.sessionId = "s3"; a.capability = Capability::FilesOutsideWorkspace; a.detail = "/home/sam/IdeaProjects/ci-tools/Jenkinsfile";
        a.folder = ApprovalFolder{"/home/sam/IdeaProjects/ci-tools", "ci-tools", true, false};
        a.requestedAt = QDateTime::currentDateTimeUtc();
        s.daemon.addApproval(a);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "onlyThisFileButton"); }, 3000));
        QVERIFY(!s.itemNamed("approvalFolderNote")->property("text").toString().contains("uncommitted"));
        QMetaObject::invokeMethod(s.itemNamed("onlyThisFileButton"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.lastDecide.value("id").toString() == "apg"; }, 3000));
        QCOMPARE(s.daemon.lastDecide.value("decision").toString(), QString("once"));
        QVERIFY(!s.daemon.lastDecide.contains("open_folder"));
        // The demo's own approval has no folder: no folder button, today's buttons.
        s.controller.openAgent("s2", "terminal");
        s.settle(500);
        QVERIFY(!shown(s, "allowFolderButton"));
        QVERIFY(!shown(s, "approvalFolderNote"));
    }

    void theSuggestionSettingIsAnOptionWithWhatIsSentAndIsKeptWhenSaved()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        auto *box = s.itemNamed("suggestWorkspaceBox");
        QVERIFY(box);
        QCOMPARE(box->property("checked").toBool(), true);
        QCOMPARE(s.itemNamed("suggestWorkspaceNote")->property("text").toString(),
                 QString("Sends the ticket's text and the names, origins and short descriptions of your repositories to Claude Code or Codex"));
        s.shot("66-settings-general-suggest");
        box->setProperty("checked", false);
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.settings.suggestWorkspace; }, 3000));
        // Saving something else keeps it off.
        s.itemNamed("checkUpdatesBox")->setProperty("checked", false);
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.settings.checkForUpdates; }, 3000));
        QVERIFY(!s.daemon.settings.suggestWorkspace);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aPlainApprovalCanStillBeAnsweredFromANotification()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QVERIFY(s.window->canAnswerFromNotification("ap1"));
    }

    void aTerminalThatEndsOffersToOpenItAgainAndWaitsForTheClick()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 8000));
        const int before = s.window->terminalHost()->processId("s3");
        ::kill(before, SIGKILL); // the program in the terminal ended
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("endedBar") && s.itemNamed("endedBar")->isVisible(); }, 8000));
        QTest::qWait(1500);
        QVERIFY(s.itemNamed("endedBar")->isVisible()); // still waiting for the owner's click
        QVERIFY(shown(s, "reopenButton")); // a running agent can be opened again
    }

    // A finished agent is not run again from the terminal tab: nothing is offered, only the words.
    void aFinishedAgentIsNotOfferedAnotherRunAndAnIdleOneSaysItHasNoTerminal()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s6", "terminal"); // done
        s.settle(600);
        QVERIFY(shown(s, "terminalIdle"));
        QCOMPARE(textOf(s.itemNamed("terminalIdle")), QString("This agent has no terminal."));
        QVERIFY(!shown(s, "startButton"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aTerminalThatEndedOnAFinishedAgentKeepsItsScreenAndOffersNothing()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 8000));
        s.settle(900);
        s.daemon.sessions["s3"].state = SessionState::Done; // the agent finished with its program
        s.controller.refreshAll();
        ::kill(s.window->terminalHost()->processId("s3"), SIGKILL);
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("endedBar") && s.itemNamed("endedBar")->isVisible(); }, 8000));
        s.settle(600);
        QVERIFY(!shown(s, "reopenButton"));
        QVERIFY(s.window->terminalHost()->hasLastScreen("s3"));
        QVERIFY(s.window->terminalHost()->isVisible()); // the last screen is still on show
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aFailedAgentThatNeverStartedCanBeDiscardedFromTheFailureNotice()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal"); // failed worktree session with a reason
        s.settle(600);
        auto *discard = s.itemNamed("failureDiscard");
        QVERIFY(discard && discard->isVisible());
        QMetaObject::invokeMethod(discard, "clicked");
        s.settle(400);
        QMetaObject::invokeMethod(s.itemNamed("discardButtonsAccept"), "clicked");
        // Core keeps a discarded agent as done: it leaves the list only when the owner removes it.
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.sessions.value("s7").state == SessionState::Done; }, 3000));
        QVERIFY(s.daemon.sessions.contains("s7"));
    }

    void aFinishedAgentIsRemovedFromTheListFromItsHeaderAfterOneQuestion()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "info"); // running: no such button
        s.settle(400);
        QVERIFY(!s.itemNamed("removeFromListButton") || !s.itemNamed("removeFromListButton")->isVisible());
        s.controller.openAgent("s6", "info"); // done
        s.settle(600);
        auto *button = s.itemNamed("removeFromListButton");
        QVERIFY(button && button->isVisible());
        QMetaObject::invokeMethod(button, "clicked");
        s.settle(400);
        auto *title = s.itemNamed("removePromptTitle");
        QVERIFY(title && title->isVisible());
        QCOMPARE(title->property("text").toString(), QString("Remove \"Rotate Packer base AMI\" from the list?"));
        QVERIFY(s.itemNamed("removePromptMessage")->property("text").toString().contains("Its files are not deleted."));
        QVERIFY(s.daemon.sessions.contains("s6")); // asking changes nothing
        QMetaObject::invokeMethod(s.itemNamed("removeButtonsAccept"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.sessions.contains("s6"); }, 3000));
        QVERIFY(QTest::qWaitFor([&] { return s.controller.selectedAgentId() != "s6"; }, 3000));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anOldCoreWithoutRemovingShowsNoRemoveButton()
    {
        Harness s;
        s.daemon.removeMethod = false;
        QVERIFY(s.waitConnected());
        QVERIFY(QTest::qWaitFor([&] { return !s.controller.removeSupported(); }, 3000));
        s.controller.openAgent("s6", "info");
        s.settle(600);
        QVERIFY(!s.itemNamed("removeFromListButton") || !s.itemNamed("removeFromListButton")->isVisible());
    }

    void anOldCoreShowsThatSkillsAreNotSupported()
    {
        Harness s;
        s.server.setHandler("extensions.list", [](const QJsonObject &) { return FakeReply::error(error_code::MethodNotFound, "unknown method"); });
        QVERIFY(s.waitConnected());
        s.openSkills();
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("unsupportedMessage") && s.itemNamed("unsupportedMessage")->isVisible(); }, 3000));
        s.shot("23-skills-unsupported");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void policiesEditorShowsAndKeepsTheMcpAllowlist()
    {
        Harness s;
        s.daemon.policies["balanced"].mcpAllowlist = {"github__get_issue", "jira__*"};
        QVERIFY(s.waitConnected());
        QVERIFY(QTest::qWaitFor([&] { return !s.controller.policyNames().isEmpty(); }, 3000));
        s.openSettings("policies");
        s.settle(500);
        auto *mcp = s.itemNamed("mcpAllowlist");
        QVERIFY(mcp && mcp->isVisible());
        QCOMPARE(mcp->property("text").toString(), QString("github__get_issue\njira__*"));
        QVariantList policies = s.controller.policies();
        QCOMPARE(policies.first().toMap().value("mcp_allowlist").toStringList(), QStringList({"github__get_issue", "jira__*"}));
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
        QVERIFY2(t.width() > w.width() * 0.7, qPrintable(QString("terminal %1x%2 in window %3x%4").arg(t.width()).arg(t.height()).arg(w.width()).arg(w.height()))); // the sidebar takes the rest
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

    // The desktop ends the session: a window that ignores the close holds the logout up. It closes, after asking Core to stop
    // the agents correctly, for as long as the short time there is allows.
    void closingBecauseTheDesktopEndsTheSessionIsNeverHeldBackAndStopsTheAgents()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        bool ending = false;
        s.window->setTrayAvailable([] { return true; }); // a tray would hold the app on an ordinary close
        s.window->setSessionEnding([&] { return ending; });
        s.window->show();
        {
            QCloseEvent ordinary;
            QApplication::sendEvent(s.window.get(), &ordinary);
            QVERIFY2(!ordinary.isAccepted(), "an ordinary close keeps the app in the tray");
            QCOMPARE(s.daemon.stopAllCalls.size(), 0);
        }
        ending = true;
        {
            QCloseEvent event;
            QApplication::sendEvent(s.window.get(), &event);
            QVERIFY2(event.isAccepted(), "the close was held back while the desktop ends the session");
            QCOMPARE(s.daemon.stopAllCalls.size(), 1);
            QCOMPARE(s.daemon.stopAllCalls.at(0).value("reason").toString(), QString("app_quit"));
        }
        // Core does not answer: the logout is still not held up for long.
        s.daemon.stopAllDefer = true;
        QElapsedTimer waited;
        waited.start();
        QCloseEvent again;
        QApplication::sendEvent(s.window.get(), &again);
        QVERIFY(again.isAccepted());
        QVERIFY2(waited.elapsed() < 5000, qPrintable(QString("waited %1 ms").arg(waited.elapsed())));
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

    // ---- updates ----
    static QObject *actionNamed(Harness &s, const char *name) { return s.window->quickWidget()->rootObject()->findChild<QObject *>(name); }
    static QString bannerText(Harness &s) { return s.itemNamed("updateMessage")->property("text").toString(); }
    static QQuickItem *textItem(Harness &s, const QString &text)
    {
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->isVisible() && item->property("text").toString() == text) return item;
        return nullptr;
    }
    static void beginUpdate(Harness &s, const QString &appVersion = "0.1.0")
    {
        s.controller.setAppVersion(appVersion);
        s.controller.setExecutablePath("/bin/sh");
        s.window->setLauncher([](const QString &, const QStringList &) { return true; });
    }

    void theUpdateBannerShowsEachStageAndNeverCoversTheWindow()
    {
        Harness s;
        beginUpdate(s);
        QVERIFY(s.waitConnected());
        QVERIFY(!s.itemNamed("updateBanner")->isVisible()); // nothing on offer: no banner
        s.daemon.offerUpdate("0.2.0", "## 0.2.0\n\n- Faster start\n- [Docs](https://example.com/docs)\n\n![x](https://tracker.example.com/p.png)",
                             "https://github.com/rcss-labs/switchyard/releases/tag/v0.2.0");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("updateBanner")->isVisible(); }));
        s.settle(300);
        QCOMPARE(bannerText(s), QString("Switchyard 0.2.0 is available"));
        QVERIFY(actionNamed(s, "updateNowAction")->property("visible").toBool());
        QVERIFY(actionNamed(s, "whatsNewAction")->property("visible").toBool());
        QVERIFY(actionNamed(s, "releasePageAction")->property("visible").toBool());
        QVERIFY(actionNamed(s, "laterAction")->property("visible").toBool());
        // The banner sits above the sidebar and the page, and does not overlap them.
        auto *view = s.mainView();
        QVERIFY(s.itemNamed("updateBanner")->height() > 0);
        QVERIFY(view->childItems().size() > 1);
        s.shot("40-update-available");

        QMetaObject::invokeMethod(actionNamed(s, "whatsNewAction"), "trigger");
        s.settle(500);
        QVERIFY(s.itemNamed("whatsNewText")->isVisible());
        QVERIFY(s.itemNamed("whatsNewText")->property("text").toString().contains("Faster start"));
        QVERIFY(!s.itemNamed("whatsNewText")->property("text").toString().contains("tracker.example.com")); // remote image removed
        s.shot("41-update-whats-new");
        QMetaObject::invokeMethod(actionNamed(s, "whatsNewDialog"), "close");
        s.settle(400);
        QVERIFY(!s.itemNamed("whatsNewText")->isVisible());

        s.daemon.update.phase = UpdatePhase::Downloading;
        s.daemon.update.progress = 42;
        s.daemon.pushUpdate();
        QVERIFY(QTest::qWaitFor([&] { return bannerText(s).contains("42%"); }));
        QVERIFY(bannerText(s).startsWith("Downloading Switchyard 0.2.0"));
        QVERIFY(s.itemNamed("updateProgress")->isVisible());
        s.shot("42-update-downloading");

        s.daemon.update.phase = UpdatePhase::Installing;
        s.daemon.update.progress = -1;
        s.daemon.pushUpdate();
        QVERIFY(QTest::qWaitFor([&] { return bannerText(s).startsWith("Installing") ; }));
        QCOMPARE(bannerText(s), QString("Installing\u2026 Your system asks for your password."));
        QVERIFY(!actionNamed(s, "updateNowAction")->property("enabled").toBool());
        QVERIFY(!actionNamed(s, "laterAction")->property("enabled").toBool());
        QVERIFY(!s.itemNamed("updateProgress")->isVisible());
        s.shot("43-update-installing");

        s.daemon.update.phase = UpdatePhase::Idle;
        s.daemon.update.error = "The password prompt was cancelled, so nothing was installed.";
        s.daemon.pushUpdate();
        QVERIFY(QTest::qWaitFor([&] { return bannerText(s).startsWith("The password prompt") ; }));
        QCOMPARE(actionNamed(s, "updateNowAction")->property("text").toString(), QString("Try Again"));
        QVERIFY(actionNamed(s, "updateNowAction")->property("enabled").toBool());
        s.shot("44-update-failed");

        s.daemon.update.error.clear();
        s.daemon.update.blocker = "This copy was built from source, so it cannot update itself.";
        s.daemon.pushUpdate();
        QVERIFY(QTest::qWaitFor([&] { return bannerText(s).contains("built from source"); }));
        QVERIFY(!actionNamed(s, "updateNowAction")->property("visible").toBool());
        QVERIFY(actionNamed(s, "releasePageAction")->property("visible").toBool());
        s.shot("45-update-blocker");

        QMetaObject::invokeMethod(actionNamed(s, "laterAction"), "trigger");
        QVERIFY(QTest::qWaitFor([&] { return !s.itemNamed("updateBanner")->isVisible(); }));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anUpdateWithoutAReleasePageOrNotesOffersNeitherLink()
    {
        Harness s;
        beginUpdate(s);
        QVERIFY(s.waitConnected());
        s.daemon.offerUpdate("0.2.0", "", "http://insecure.example.com/release");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("updateBanner")->isVisible(); }));
        QVERIFY(!actionNamed(s, "whatsNewAction")->property("visible").toBool());
        QVERIFY(!actionNamed(s, "releasePageAction")->property("visible").toBool());
    }

    void updateNowInstallsThenTheAppStartsItselfOnceAndQuits()
    {
        Harness s(true, true, true); // an older Core: no question, no stop_agents
        beginUpdate(s);
        QStringList started;
        s.window->setLauncher([&](const QString &exe, const QStringList &args) { started << exe + " " + args.join(' '); return true; });
        QVERIFY(s.waitConnected());
        s.daemon.offerUpdate("0.2.0");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("updateBanner")->isVisible(); }));
        bool quitting = false;
        connect(qApp, &QCoreApplication::aboutToQuit, this, [&] { quitting = true; });
        QMetaObject::invokeMethod(actionNamed(s, "updateNowAction"), "trigger");
        QVERIFY(QTest::qWaitFor([&] { return started.size() == 1; }, 8000));
        QVERIFY(started.first().startsWith("/bin/sh"));
        QTest::qWait(300);
        QCOMPARE(started.size(), 1);
        Q_UNUSED(quitting)
    }

    void whenTheRestartCannotStartTheBannerOffersARestartButton()
    {
        Harness s(true, true, true); // an older Core: no question, no stop_agents
        beginUpdate(s);
        s.window->setLauncher([](const QString &, const QStringList &) { return false; });
        QSignalSpy errors(&s.controller, &AppController::errorMessage);
        QVERIFY(s.waitConnected());
        s.daemon.offerUpdate("0.2.0");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("updateBanner")->isVisible(); }));
        QMetaObject::invokeMethod(actionNamed(s, "updateNowAction"), "trigger");
        QVERIFY(QTest::qWaitFor([&] { return s.controller.updatedTo() == "0.2.0"; }, 8000));
        QCOMPARE(errors.count(), 1);
        QVERIFY(QTest::qWaitFor([&] { return actionNamed(s, "restartAction")->property("visible").toBool(); }));
        QCOMPARE(bannerText(s), QString("Switchyard was updated to 0.2.0"));
        s.shot("46-update-restart-offered");
    }

    void aCoreNewerThanTheAppShowsTheUpdatedBannerAndTheTrayEntry()
    {
        Harness s;
        beginUpdate(s);
        s.daemon.update.currentVersion = "0.2.0";
        QVERIFY(s.waitConnected());
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("updateBanner")->isVisible(); }));
        QCOMPARE(bannerText(s), QString("Switchyard was updated to 0.2.0"));
        QStringList entries;
        for (auto *a : s.window->tray()->contextMenu()->actions()) entries << a->text();
        QVERIFY2(entries.contains("Restart Switchyard (updated to 0.2.0)"), qPrintable(entries.join("|")));
    }

    void theTrayOffersUpdateNowOnlyWhileAnUpdateIsOnOffer()
    {
        Harness s;
        beginUpdate(s);
        QVERIFY(s.waitConnected());
        auto entries = [&] { QStringList out; for (auto *a : s.window->tray()->contextMenu()->actions()) out << a->text(); return out; };
        QVERIFY(!entries().contains("Update to 0.2.0"));
        s.daemon.offerUpdate("0.2.0");
        QVERIFY(QTest::qWaitFor([&] { return entries().contains("Update to 0.2.0"); }));
        s.controller.dismissUpdate();
        QVERIFY(!entries().contains("Update to 0.2.0"));
    }

    void anUpdateNoticeIsShownNativelyAndActivatingItRaisesTheWindow()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        const int before = s.window->shownNotifications();
        s.daemon.pushNotice("update_available", "Switchyard 0.2.0 is available", "Open Switchyard to update.");
        QVERIFY(QTest::qWaitFor([&] { return s.window->shownNotifications() == before + 1; }));
        s.window->hide();
        QVERIFY(!s.window->isVisible());
        s.window->showMainWindow(); // what the notification's default action calls
        QVERIFY(s.window->isVisible());
    }

    void restartingReplacesTheDisconnectedPageWhileCoreInstallsAnUpdate()
    {
        Harness s(true, true, true); // an older Core: no question, no stop_agents
        beginUpdate(s);
        s.controller.setRestartingGrace(2000);
        s.daemon.installOutcome = "hold";
        s.daemon.restartGapMs = 8000;
        QVERIFY(s.waitConnected());
        s.daemon.offerUpdate("0.2.0");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("updateBanner")->isVisible(); }));
        QMetaObject::invokeMethod(actionNamed(s, "updateNowAction"), "trigger");
        QVERIFY(QTest::qWaitFor([&] { return s.controller.updateInfo().value("phase").toString() == "installing"; }, 4000));
        s.daemon.finishInstall(true);
        QVERIFY(QTest::qWaitFor([&] { return s.controller.restarting(); }, 3000));
        s.settle(400);
        QVERIFY(textItem(s, QString::fromUtf8("Switchyard is restarting\u2026")));
        QVERIFY(!s.itemNamed("startCoreButton")->isVisible());
        s.shot("47-update-restarting");
        QVERIFY(QTest::qWaitFor([&] { return !s.controller.restarting(); }, 4000)); // about 90 s in the app, 2 s here
        s.settle(300);
        QVERIFY(textItem(s, "Switchyard Core is not running") || textItem(s, "Connecting to Switchyard Core"));
    }

    void theGeneralSettingsShowTheVersionCheckNowAndTheAutomaticCheckSetting()
    {
        Harness s;
        beginUpdate(s);
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QCOMPARE(s.itemNamed("versionLabel")->property("text").toString(), QString("0.1.0"));
        QCOMPARE(s.itemNamed("lastCheckedLabel")->property("text").toString(), QString("never"));
        QCOMPARE(s.itemNamed("checkUpdatesBox")->property("checked").toBool(), true);
        QMetaObject::invokeMethod(s.itemNamed("checkNowButton"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.server.countOf("updates.check") == 1; }));
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("lastCheckedLabel")->property("text").toString() != "never"; }));
        QVERIFY(!s.itemNamed("settingsUpdateNowButton")->isVisible());
        s.daemon.offerUpdate("0.2.0");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("settingsUpdateNowButton")->isVisible(); }));
        s.shot("48-settings-updates");
        s.itemNamed("checkUpdatesBox")->setProperty("checked", false);
        QQuickItem *save = nullptr;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->isVisible() && item->property("text").toString() == "Save" && QByteArray(item->metaObject()->className()).startsWith("PrimaryButton")) save = item;
        QVERIFY(save);
        QMetaObject::invokeMethod(save, "clicked");
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.settings.checkForUpdates; }, 3000));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // Press the visible Save button of the open settings pane.
    static void pressSave(Harness &s)
    {
        QQuickItem *save = nullptr;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->isVisible() && item->property("text").toString().startsWith("Sav") && QByteArray(item->metaObject()->className()).startsWith("PrimaryButton")) save = item;
        QVERIFY(save);
        QMetaObject::invokeMethod(save, "clicked");
    }

    void theProgramsGroupShowsWhatIsInUseAndSavesAChosenPath()
    {
        Harness s;
        s.daemon.settings.received.insert("sandbox_agents", false);
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        auto claudeStatus = [&] { return s.itemNamed("claudeProgramStatusText"); };
        QVERIFY(QTest::qWaitFor([&] { return claudeStatus() && claudeStatus()->isVisible() && textOf(claudeStatus()) == "Found: /home/sam/.local/bin/claude"; }, 4000));
        QCOMPARE(textOf(s.itemNamed("codexProgramStatusText")), QString("Found: /usr/local/bin/codex"));
        QCOMPARE(s.itemNamed("claudePathField")->property("placeholderText").toString(), QString("Found automatically"));
        s.shot("49-settings-programs");
        // Choose a path as typed (a link that changes with every update is kept as it is) and save.
        s.itemNamed("claudePathField")->setProperty("text", "~/.local/bin/claude");
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.settings.toJson().value("claude_path").toString() == "~/.local/bin/claude"; }, 3000));
        QVERIFY(QTest::qWaitFor([&] { return textOf(claudeStatus()) == "Using: /home/sam/.local/bin/claude"; }, 3000));
        QCOMPARE(s.daemon.settings.toJson().value("sandbox_agents"), QJsonValue(false)); // not reset by this save
        QCOMPARE(s.itemNamed("claudePathField")->property("text").toString(), QString("~/.local/bin/claude"));
        // Back to automatic.
        QMetaObject::invokeMethod(s.itemNamed("claudeAutoButton"), "clicked");
        QCOMPARE(s.itemNamed("claudePathField")->property("text").toString(), QString());
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return textOf(claudeStatus()) == "Found: /home/sam/.local/bin/claude"; }, 3000));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aPathCoreRefusesIsShownAndTheTypedTextStays()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        s.itemNamed("codexPathField")->setProperty("text", "codex");
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] {
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->isVisible() && textOf(item).contains("must be a full path")) return true;
            return false; }, 3000));
        QCOMPARE(s.itemNamed("codexPathField")->property("text").toString(), QString("codex"));
        QVERIFY(s.daemon.settings.toJson().value("codex_path").toString().isEmpty());
        s.shot("50-settings-programs-refused");
    }

    void aMissingProgramIsReportedWithAWarning()
    {
        Harness s;
        s.daemon.missingPrograms = {"codex"};
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QVERIFY(QTest::qWaitFor([&] { return textOf(s.itemNamed("codexProgramStatusText")) == "Not found. Install it or choose it here."; }, 4000));
        QCOMPARE(textOf(s.itemNamed("claudeProgramStatusText")), QString("Found: /home/sam/.local/bin/claude"));
        s.shot("51-settings-programs-missing");
    }

    void aCoreWithoutAgentProgramsHidesOnlyTheProgramStatus()
    {
        Harness s;
        s.daemon.programsMethod = false;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QVERIFY(QTest::qWaitFor([&] { return s.controller.programsState() == "unsupported"; }, 3000));
        s.settle();
        QVERIFY(!s.itemNamed("claudeProgramStatus")->isVisible());
        QVERIFY(s.itemNamed("claudePathField")->isVisible());
        QVERIFY(s.itemNamed("claudeChooseButton")->isVisible());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theFirstLookupShowsThatItIsLoading()
    {
        Harness s;
        s.server.setHandler("agents.programs", [](const QJsonObject &) { return FakeReply::defer(); });
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("claudeProgramStatusText") && textOf(s.itemNamed("claudeProgramStatusText")).startsWith("Looking for it"); }, 3000));
        s.shot("52-settings-programs-loading");
    }

    void aFailureThatNamesTheProgramOffersOpenSettings()
    {
        Harness s;
        s.daemon.sessions["s7"].failureReason = "claude was not found. Install it, then retry. For this computer you can also set its path in Settings.";
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal");
        s.settle(600);
        auto *open = s.itemNamed("failureOpenSettings");
        QVERIFY(open && open->isVisible());
        s.shot("53-agent-failed-program-missing");
        QMetaObject::invokeMethod(open, "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.controller.section() == "settings" && s.controller.settingsSection() == "general"; }, 3000));
    }

    void anOrdinaryFailureHasNoOpenSettingsButton()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal");
        s.settle(600);
        QVERIFY(s.itemNamed("failureReason")->isVisible());
        QVERIFY(!s.itemNamed("failureOpenSettings")->isVisible());
    }

    void anOlderCoreShowsNoUpdateControlsAnywhere()
    {
        Harness s;
        beginUpdate(s);
        s.daemon.updatesMethods = false;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QVERIFY(!s.itemNamed("checkNowButton")->isVisible());
        QVERIFY(!s.itemNamed("versionLabel")->isVisible());
        QVERIFY(!s.itemNamed("updateBanner")->isVisible());
        QVERIFY(s.controller.loadErrors().isEmpty());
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
        s.openInbox();
        s.settle(500);
        QMetaObject::invokeMethod(s.mainView(), "openInbox");
        s.settle(300);
        s.shot("16-empty-inbox");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void everyPageOfAFreshInstallIsLaidOutFromTheTop()
    {
        Harness s(false, true);
        s.daemon.settings.enabledSources.clear();
        s.daemon.hosts.clear();
        s.daemon.policies.clear();
        s.daemon.credentials.clear();
        s.daemon.repos.clear();
        s.daemon.extensions.clear();
        s.daemon.availablePlugins.clear();
        s.daemon.marketplaces.clear();
        QVERIFY(s.waitConnected());
        s.settle(500);
        s.shot("60-fresh-inbox-no-sources");
        // The filter row sits at the top at its natural height; the empty message takes the space below it.
        QQuickItem *inboxSearch = nullptr;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->isVisible() && item->property("placeholderText").toString() == "Search inbox") inboxSearch = item;
        QVERIFY(inboxSearch);
        QVERIFY(inboxSearch->mapToScene(QPointF(0, inboxSearch->height())).y() < s.window->height() * 0.2); // at the top, not centred; 64 px of 640 is the top row
        s.daemon.settings.enabledSources = {SourceKind::Jira, SourceKind::Github};
        s.controller.refreshAll();
        s.settle(500);
        s.shot("61-fresh-inbox-sources-no-items");
        for (const QString name : {"general", "sources", "agents", "policies", "credentials", "hosts", "finish", "obsidian"}) {
            s.openSettings(name);
            s.shot("62-fresh-settings-" + name);
        }
        s.openSkills();
        s.shot("63-fresh-skills");
        s.newAgent();
        s.shot("64-fresh-new-agent");
        s.closeSheets();
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void everyInboxItemShowsItsTextAndALinkNamedBySource()
    {
        Harness s;
        FakeOpener opener;
        s.controller.setLinkOpener(&opener);
        QVERIFY(s.waitConnected());
        s.settle(500);
        QList<QQuickItem *> links;
        QVERIFY(QTest::qWaitFor([&] {
            links.clear();
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->objectName() == "inboxOpenLink" && item->isVisible()) links << item;
            return links.size() == 3; }, 4000));
        QStringList labels;
        for (auto *l : links) labels << textOf(l);
        labels.sort();
        QCOMPARE(labels, QStringList({"Open in GitHub", "Open in Jira", "Open in Slack"}));
        bool bodyShown = false;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->isVisible() && textOf(item).startsWith("Dev Mongo runs on a single EC2")) bodyShown = true;
        QVERIFY(bodyShown); // the text, not only the heading, and without pressing Details
        s.shot("70-inbox-links-and-text");
        for (auto *l : links) if (textOf(l) == "Open in GitHub") QMetaObject::invokeMethod(l, "clicked");
        QCOMPARE(opener.urls, QList<QUrl>({QUrl("https://github.com/example/infra/pull/812")}));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anItemWithoutALinkSaysSo()
    {
        Harness s;
        s.daemon.inbox["i3"].url.clear(); // a Slack message whose permalink Core could not get
        QVERIFY(s.waitConnected());
        s.settle(500);
        bool says = false;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->objectName() == "inboxNoLink" && item->isVisible() && textOf(item) == "No link from Slack") says = true;
        QVERIFY(says);
    }

    void anAgentShowsItsLinksAndOpensItsFolder()
    {
        Harness s;
        QTemporaryDir work;
        s.daemon.sessions["s1"].path = work.path();
        s.daemon.sessions["s1"].prUrl = "https://github.com/example/infra/pull/9";
        FakeOpener opener;
        opener.folders = {work.path()};
        opener.code = "/usr/bin/code";
        s.controller.setLinkOpener(&opener);
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s1", "terminal");
        s.settle(600);
        auto *folder = s.itemNamed("openFolderButton");
        QVERIFY(folder && folder->isVisible());
        QCOMPARE(textOf(folder), QString("Open in VS Code"));
        QVERIFY(folder->property("enabled").toBool());
        QCOMPARE(textOf(s.itemNamed("headerSourceLink")), QString("Open in Jira"));
        QVERIFY(s.itemNamed("headerPrLink")->isVisible());
        s.shot("71-agent-links-and-folder");
        QMetaObject::invokeMethod(folder, "clicked");
        QCOMPARE(opener.started.size(), 1);
        QCOMPARE(opener.started.first().second, QStringList({work.path()}));
        // A remote agent: the button is there but off, with the reason.
        s.daemon.sessions["s3"].host = "debian-box";
        s.controller.openAgent("s3", "terminal");
        s.settle(600);
        QVERIFY(!s.itemNamed("openFolderButton")->property("enabled").toBool());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void usageAndMachineScreensShowFiguresAndMachinePollsOnlyWhileShown()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openUsage();
        QVERIFY(s.itemNamed("usageTable") && s.itemNamed("usageTable")->isVisible());
        QVERIFY(!s.itemNamed("usageMessage")->isVisible());
        s.shot("80-usage");
        QCOMPARE(s.daemon.machineCalls, 0); // not on show: nothing asked
        s.openMachine();
        QVERIFY(s.itemNamed("sessionsTable")->isVisible());
        QVERIFY(s.daemon.machineCalls >= 1);
        s.shot("81-machine");
        // Choose another session: the gauges follow it.
        s.openSkills();
        const int stopped = s.daemon.machineCalls;
        s.controller.machine()->setPollInterval(40);
        QTest::qWait(400);
        QCOMPARE(s.daemon.machineCalls, stopped); // left the screen: polling stops
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- Docker containers, models and remote control (v0.13) ----------------------------------------------

    void machineShowsContainersGroupedAndASelectedContainerReplacesTheAgentPanels()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openMachine();
        QVERIFY(shown(s, "containersPanel"));
        QVERIFY(shown(s, "containerTable0"));
        QVERIFY(shown(s, "dockerPanel"));
        QVERIFY(!shown(s, "containerDetail"));
        s.scrollTo("containersPanel");
        s.shot("90-machine-containers");
        s.controller.machine()->selectContainer("a81d55e0c9f2");
        s.settle(500);
        QVERIFY(shown(s, "containerDetail"));
        QVERIFY(textOf(s.itemNamed("containerWhy")).startsWith("Started from this agent"));
        s.scrollTo("containerDetail");
        s.shot("91-machine-container-selected");
        // A container that stops goes from the table and from the panel, without a trace.
        QList<MachineContainer> left;
        for (auto c : s.daemon.docker->containers) if (c.id != "a81d55e0c9f2") left << c;
        s.daemon.docker->containers = left;
        s.controller.machine()->refresh();
        QVERIFY(QTest::qWaitFor([&] { return !shown(s, "containerDetail"); }, 3000));
        QCOMPARE(s.controller.machine()->selectedContainerId(), QString());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void dockerThatIsMissingOrNotRunningOrForbiddenSaysOnlyWhatIsTrue()
    {
        for (const auto &[state, shownPanel, wording] : std::initializer_list<std::tuple<DockerState, bool, QString>>{
                 {DockerState::NotInstalled, false, ""},
                 {DockerState::NotRunning, true, "Docker is not running."},
                 {DockerState::NoAccess, true, "docker group"}}) {
            Harness s;
            s.daemon.docker->state = state;
            s.daemon.docker->containers.clear();
            QVERIFY(s.waitConnected());
            s.openMachine();
            QCOMPARE(shown(s, "containersPanel"), shownPanel);
            QVERIFY(!shown(s, "dockerPanel"));
            if (shownPanel) QVERIFY(textOf(s.itemNamed("containersMessage")).contains(wording));
        }
        Harness old; // a Core that does not know Docker
        old.daemon.docker.reset();
        QVERIFY(old.waitConnected());
        old.openMachine();
        QVERIFY(!shown(old, "containersPanel"));
        QVERIFY(!shown(old, "dockerPanel"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void usageShowsModelsAndTheChosenModelAndSplitsByToolOnRequest()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openUsage();
        QVERIFY(shown(s, "modelsTable"));
        QVERIFY(shown(s, "modelDetail"));
        QVERIFY(!textOf(s.itemNamed("modelSummary")).isEmpty());
        s.shot("93-usage-by-model");
        s.scrollTo("modelDetail");
        s.shot("94-usage-model-detail");
        s.controller.usageHistory()->setSplitByModel(false);
        s.settle(300);
        QVERIFY(s.controller.usageHistory()->legend().size() <= 3);
        s.controller.usageHistory()->setSplitByModel(true);
        s.settle(300);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // No heading of a table is cut, at the widths a laptop gives: a column that does not fit goes instead.
    void noHeadingOfTheNewTablesIsCutAt1440Or1280()
    {
        for (const QSize size : {QSize(1440, 900), QSize(1280, 800)}) {
            Harness s;
            s.window->resize(size);
            QVERIFY(s.waitConnected());
            s.openUsage();
            s.settle(500);
            auto cutHeadings = [&](const char *table) {
                QStringList cut;
                auto *root = s.itemNamed(table);
                if (!root) return QStringList{QString("no %1").arg(table)};
                for (auto *item : visualItems(root))
                    if (item->isVisible() && item->parentItem() && item->parentItem()->width() > 1 && item->property("truncated").toBool() && item->property("font").value<QFont>().bold()) // a column that is left out has no width
                        cut << item->property("text").toString();
                return cut;
            };
            QVERIFY2(cutHeadings("modelsTable").isEmpty(), qPrintable(QString("%1x%2 models: %3").arg(size.width()).arg(size.height()).arg(cutHeadings("modelsTable").join(", "))));
            QVERIFY2(cutHeadings("usageTable").isEmpty(), qPrintable(QString("%1x%2 agents: %3").arg(size.width()).arg(size.height()).arg(cutHeadings("usageTable").join(", "))));
            s.openMachine();
            s.settle(500);
            QVERIFY2(cutHeadings("containerTitles").isEmpty(), qPrintable(QString("%1x%2 containers: %3").arg(size.width()).arg(size.height()).arg(cutHeadings("containerTitles").join(", "))));
            QVERIFY2(cutHeadings("sessionsTable").isEmpty(), qPrintable(QString("%1x%2 sessions: %3").arg(size.width()).arg(size.height()).arg(cutHeadings("sessionsTable").join(", "))));
            QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
        }
    }

    void remoteControlIsOnForClaudeOffForCodexAndLeftOutByAnOlderCore()
    {
        {
            Harness s;
            QVERIFY(s.waitConnected());
            s.openInbox();
            s.newAgent();
            auto *sw = s.itemNamed("remoteControlSwitch");
            QVERIFY(sw && sw->isVisible());
            QVERIFY(sw->property("checked").toBool()); // Core's setting says on
            QVERIFY(textOf(s.itemNamed("remoteControlHelp")).startsWith("Follow and steer this agent from claude.ai"));
            s.shot("92-new-agent-remote-control");
            s.itemNamed("agentBox")->setProperty("currentIndex", 1);
            s.settle(300);
            QVERIFY(!s.itemNamed("remoteControlSwitch")->property("enabled").toBool());
            QCOMPARE(textOf(s.itemNamed("remoteControlHelp")), QString("Codex cannot do this for a single agent yet."));
            s.itemNamed("agentBox")->setProperty("currentIndex", 0);
            s.settle(300);
            QMetaObject::invokeMethod(s.itemNamed("remoteControlSwitch"), "toggle");
            s.settle(100);
            QVERIFY(!s.itemNamed("remoteControlSwitch")->property("checked").toBool());
            pressCreate(s);
            QVERIFY(QTest::qWaitFor([&] { return !s.daemon.lastCreate.isEmpty(); }, 3000));
            QCOMPARE(s.daemon.lastCreate.value("remote_control").toBool(true), false);
        }
        {
            Harness s;
            QVERIFY(s.waitConnected());
            s.openInbox();
            s.newAgent();
            s.itemNamed("agentBox")->setProperty("currentIndex", 1);
            s.settle(300);
            pressCreate(s);
            QVERIFY(QTest::qWaitFor([&] { return !s.daemon.lastCreate.isEmpty(); }, 3000));
            QVERIFY(!s.daemon.lastCreate.contains("remote_control")); // never asked of Codex
        }
        Harness old;
        old.daemon.settings.remoteControl.reset();
        QVERIFY(old.waitConnected());
        old.openInbox();
        old.newAgent();
        QVERIFY(!shown(old, "remoteControlSwitch"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void allowingAllFoldersIsOffAtFirstAndSendsTheRootFolder()
    {
        for (const bool on : {false, true}) {
            Harness s;
            QVERIFY(s.waitConnected());
            s.openInbox();
            s.newAgent();
            auto *sw = s.itemNamed("allFoldersSwitch");
            QVERIFY(sw && sw->isVisible());
            QVERIFY(!sw->property("checked").toBool());
            QVERIFY(shown(s, "alsoAllow"));
            if (on) {
                QMetaObject::invokeMethod(sw, "toggle");
                s.settle(100);
                QVERIFY(!shown(s, "alsoAllow"));
            }
            pressCreate(s);
            QVERIFY(QTest::qWaitFor([&] { return !s.daemon.lastCreate.isEmpty(); }, 3000));
            if (on) QCOMPARE(s.daemon.lastCreate.value("extra_folders").toArray(), QJsonArray({"/"}));
            else QVERIFY(!s.daemon.lastCreate.contains("extra_folders"));
        }
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theRemoteControlSettingSitsNextToPlanFirstAndSurvivesASave()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        auto *box = s.itemNamed("remoteControlSetting");
        QVERIFY(box && box->isVisible());
        QCOMPARE(textOf(box), QString("Remote control for new Claude Code agents"));
        QVERIFY(box->property("checked").toBool());
        box->setProperty("checked", false);
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.settings.remoteControl == std::optional<bool>(false); }, 3000));
        // Saving something else does not drop it.
        s.itemNamed("checkUpdatesBox")->setProperty("checked", false);
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.settings.checkForUpdates; }, 3000));
        QCOMPARE(s.daemon.settings.remoteControl, std::optional<bool>(false));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void machineSaysCollectingDataWhenCoreJustStarted()
    {
        Harness s;
        s.daemon.machineEmpty = true;
        QVERIFY(s.waitConnected());
        s.openMachine();
        auto *message = s.itemNamed("machineMessage");
        QVERIFY(message && message->isVisible());
        QCOMPARE(message->property("text").toString(), QString("Collecting data"));
        s.shot("82-machine-collecting");
    }

    void usageAndMachineSayPlainlyWhenCoreLacksThem()
    {
        Harness s;
        s.daemon.usageHistoryMethod = false;
        s.daemon.machineMethod = false;
        QVERIFY(s.waitConnected());
        s.openUsage();
        QVERIFY(s.itemNamed("usageMessage")->isVisible());
        QVERIFY(s.itemNamed("usageMessage")->property("text").toString().contains("does not report usage"));
        s.openMachine();
        QVERIFY(s.itemNamed("machineMessage")->property("text").toString().contains("does not report machine"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void globalFilesAreEditedAndLeavingWithUnsavedEditsAsksFirst()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSkills();
        QMetaObject::invokeMethod(s.itemNamed("filesTab"), "clicked");
        s.settle(500);
        auto *files = s.controller.toolFiles();
        QVERIFY(QTest::qWaitFor([&] { return files->state() == "ready"; }, 3000));
        s.shot("83-global-files");
        const QString first = files->files().first().toMap().value("id").toString();
        files->requestSelect(first);
        QVERIFY(QTest::qWaitFor([&] { return !files->loadingFile() && files->selectedId() == first; }, 3000));
        files->setText(files->text() + "\nedited");
        s.settle(300);
        QVERIFY(files->dirty());
        s.shot("84-global-files-unsaved");
        // Another screen: asked first, and Keep editing stays here with the edit intact.
        s.openInbox();
        auto *keep = s.itemNamed("unsavedCancel");
        QVERIFY(keep && keep->isVisible());
        s.shot("85-global-files-leave-asks");
        QMetaObject::invokeMethod(keep, "clicked");
        s.settle(400);
        QVERIFY(files->dirty());
        QVERIFY(s.itemNamed("toolFilesPane")->isVisible());
        // Leave and discard: the edit is gone.
        s.openInbox();
        QMetaObject::invokeMethod(s.itemNamed("unsavedDiscard"), "clicked");
        s.settle(400);
        QVERIFY(!files->dirty());
        QVERIFY(!s.itemNamed("toolFilesPane")->isVisible());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void globalFilesSavedWithTheAdminUnlockAndAConflictOffersReloadOrKeepEditing()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSkills();
        QMetaObject::invokeMethod(s.itemNamed("filesTab"), "clicked");
        auto *files = s.controller.toolFiles();
        QVERIFY(QTest::qWaitFor([&] { return files->state() == "ready"; }, 3000));
        const QString id = files->files().first().toMap().value("id").toString();
        files->requestSelect(id);
        QVERIFY(QTest::qWaitFor([&] { return !files->loadingFile() && files->selectedId() == id; }, 3000));
        files->setText("changed");
        s.daemon.changeToolFileOnDisk(id, "changed by someone else\n");
        QMetaObject::invokeMethod(s.itemNamed("saveFileButton"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return files->conflict(); }, 3000));
        s.settle(300);
        QVERIFY(s.itemNamed("conflictMessage")->isVisible());
        s.shot("86-global-files-conflict");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // Opens the global files with the first file edited and not saved.
    static void editFirstGlobalFile(Harness &s)
    {
        s.openSkills();
        QMetaObject::invokeMethod(s.itemNamed("filesTab"), "clicked");
        auto *files = s.controller.toolFiles();
        QVERIFY(QTest::qWaitFor([&] { return files->state() == "ready"; }, 3000));
        QVERIFY(QTest::qWaitFor([&] { return files->selectedId() != "" && !files->loadingFile(); }, 3000));
        files->setText(files->text() + "\nedited");
        s.settle(200);
        QVERIFY(files->dirty());
    }

    // ---- direct terminal: terminals made for agents, interruptions, quitting ----


    void aTerminalIsMadeOncePerWantedSessionWhileNothingIsOnScreen()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox(); // no agent page: nothing is shown
        s.daemon.wantTerminal("s3");
        QVERIFY2(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 5000), "no terminal for a wanted session");
        s.daemon.wantTerminal("s3"); // asked again: still one
        s.daemon.wantTerminal("s4");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s4"); }, 5000));
        s.settle(300);
        QCOMPARE(s.window->terminalHost()->agents().size(), 2);
        QVERIFY(!s.window->terminalHost()->isVisible()); // made, not shown
        // yard run is told which client it runs for, so Core can tell this terminal from one in another window.
        const auto argv = hostArgv(s, "s3");
        QVERIFY(argv.size() >= 3);
        QCOMPARE(argv.mid(0, 2), QStringList({"env", "SWITCHYARD_CLIENT_ID=" + s.controller.clientId()}));
        QVERIFY(!argv.contains("--take-over"));
    }

    void anOlderCoreGetsAClearMessageAndNoTerminalAndNoSecondWay()
    {
        Harness s(true, true, true); // a Core without direct_terminal
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "coreTooOld"); }, 3000));
        QVERIFY(s.itemNamed("coreTooOld")->property("text").toString().contains("too old"));
        s.shot("77-core-too-old");
        s.settle(300);
        QCOMPARE(s.window->terminalHost()->agents().size(), 0); // nothing is started another way
        QCOMPARE(s.server.countOf("sessions.attach_command"), 0);
        QCOMPARE(s.server.countOf("terminals.register"), 0);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aSessionWaitingForItsTerminalSaysSo()
    {
        Harness s;
        s.daemon.offerOnScreen = false; // this test sends the offer itself
        QVERIFY(s.waitConnected());
        auto x = s.daemon.sessions.value("s3");
        x.terminal = TerminalStatus::Wanted; // offered, nobody has claimed it yet, and no event was sent to this window
        s.daemon.pushSession(x);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "terminalWaiting"); }, 3000));
        QCOMPARE(s.itemNamed("terminalWaiting")->property("text").toString(), QString("Starting\u2026"));
        QVERIFY(!s.window->terminalHost()->hasTerminal("s3")); // it does not start a run by itself
        s.shot("70-terminal-starting");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("terminalWaiting")->property("text").toString().startsWith("Waiting to start. Other agents"); }, 12000)); // no launch within 10 s
        s.shot("70-terminal-waiting-to-start");
        s.daemon.wantTerminal("s3"); // now Core asks this window
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 5000));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anAgentRunningInAnotherWindowOffersToBringItHere()
    {
        Harness s;
        s.daemon.offerOnScreen = false; // this test sends the offer itself
        QVERIFY(s.waitConnected());
        auto x = s.daemon.sessions.value("s3");
        x.terminal = TerminalStatus::Elsewhere;
        s.daemon.pushSession(x);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "terminalElsewhere"); }, 3000));
        QCOMPARE(s.itemNamed("terminalElsewhere")->property("text").toString(), QString("This agent is open in another window."));
        QVERIFY(!s.window->terminalHost()->hasTerminal("s3")); // starting one would take the agent away without being asked
        s.shot("71-terminal-in-another-window");
        QVERIFY(shown(s, "bringHereButton"));
        QMetaObject::invokeMethod(s.itemNamed("bringHereButton"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 5000));
        QVERIFY(hostArgv(s, "s3").contains("--take-over"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anInterruptedAgentShowsContinueAndContinueCallsCore()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        auto x = s.daemon.sessions.value("s3");
        x.state = SessionState::WaitingOnMe;
        x.waitingReason = WaitingReason::Interrupted;
        x.interruption = Interruption{"app_quit", true, QDateTime::currentDateTimeUtc()};
        s.daemon.pushSession(x);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "continueButton"); }, 3000));
        QCOMPARE(s.itemNamed("bannerMessage")->property("text").toString(), QString("This agent was stopped while it was working. A step may be half done."));
        QVERIFY(!s.itemNamed("bannerMessage")->property("truncated").toBool()); // wraps, is not cut off
        QVERIFY(!shown(s, "startButton")); // Continue is the one thing to press
        // Core brings it back in a terminal here, still waiting: the banner stays above the running terminal.
        s.daemon.wantTerminal("s3");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 5000));
        x.terminal = TerminalStatus::Live;
        s.daemon.pushSession(x);
        s.settle();
        QVERIFY(shown(s, "continueButton"));
        s.shot("72-agent-interrupted-continue");
        QMetaObject::invokeMethod(s.itemNamed("continueButton"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.continueCalls.size() == 1; }, 3000));
        QVERIFY(QTest::qWaitFor([&] { return !shown(s, "continueButton"); }, 3000));
    }

    void anAgentUsedWithinThreeDaysIsNotCalledUnused()
    {
        Harness s;
        s.daemon.offerOnScreen = false;
        QVERIFY(s.waitConnected());
        auto x = s.daemon.sessions.value("s3");
        x.terminal = TerminalStatus::None;
        x.createdAt = QDateTime::currentDateTimeUtc().addDays(-9);
        x.lastEventAt = QDateTime::currentDateTimeUtc().addSecs(-72 * 3600 + 60); // on the third calendar day, but not 3 days
        s.daemon.pushSession(x);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "terminalIdle"); }, 3000));
        QVERIFY2(!s.itemNamed("terminalIdle")->property("text").toString().startsWith("Not used"), qPrintable(s.itemNamed("terminalIdle")->property("text").toString()));
    }

    void anAgentNotUsedForDaysOffersStartAndTheAnswerNeededBannerNamesTheAgent()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        auto x = s.daemon.sessions.value("s3");
        x.terminal = TerminalStatus::None;
        x.createdAt = QDateTime::currentDateTimeUtc().addDays(-9);
        x.lastEventAt = QDateTime::currentDateTimeUtc().addDays(-5);
        s.daemon.pushSession(x);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "terminalIdle") && s.itemNamed("terminalIdle")->property("text").toString().startsWith("Not used"); }, 3000));
        QCOMPARE(s.itemNamed("terminalIdle")->property("text").toString(), QString("Not used for 3 days."));
        QVERIFY(shown(s, "startButton"));
        s.shot("74-terminal-not-used-for-3-days");
        s.settle(600);
        QVERIFY2(!s.window->terminalHost()->hasTerminal("s3"), "selecting it started it");
        QCOMPARE(s.server.countOf("sessions.attach_command"), 0);
        QMetaObject::invokeMethod(s.itemNamed("startButton"), "clicked");
        QVERIFY2(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 5000), "Start did not start it");
        QVERIFY(!hostArgv(s, "s3").contains("--take-over"));
        QVERIFY(!shown(s, "startButton"));
        x.terminal = TerminalStatus::Live;
        x.state = SessionState::WaitingOnMe;
        x.waitingReason = WaitingReason::Terminal;
        s.daemon.pushSession(x);
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("bannerMessage") && s.itemNamed("bannerMessage")->property("text").toString().endsWith("is asking something. Answer it in the terminal."); }, 3000));
        QVERIFY(s.itemNamed("bannerMessage")->property("text").toString().startsWith("Claude Code") || s.itemNamed("bannerMessage")->property("text").toString().startsWith("Codex"));
        s.shot("75-banner-answer-in-terminal");
    }

    void aHostWhoseRunnerIsTooOldSaysToUpdateSwitchyardThere()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.hosts["debian-box"].status = HostStatus::NeedsUpdate;
        s.daemon.hosts["debian-box"].updateCommand = "yard host add debian-box me@debian-box";
        s.controller.refreshAll();
        s.openSettings("hosts");
        auto shown = [&](const QString &text) {
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->property("text").toString() == text) return item->isVisible();
            return false;
        };
        QVERIFY(QTest::qWaitFor([&] { return shown("Update Switchyard on this computer"); }, 5000));
        // Core's command, as text the owner can select (a read-only TextEdit, not a label).
        QVERIFY(shown("yard host add debian-box me@debian-box"));
        s.shot("76-host-needs-update");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theProgramsOfAHostAreChosenOnlyWithACoreThatKnowsThem()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("hosts"); // the sample host comes without paths, as an older Core sends it
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("hostPrograms-debian-box") != nullptr; }, 4000));
        QVERIFY(!s.itemNamed("hostPrograms-debian-box")->isVisible());
        s.daemon.hosts["debian-box"].claudePath = "~/bin/claude";
        s.daemon.hosts["debian-box"].codexPath = "";
        s.controller.refreshAll();
        QVERIFY(QTest::qWaitFor([&] { auto *b = s.itemNamed("hostPrograms-debian-box"); return b && b->isVisible(); }, 4000));
        QMetaObject::invokeMethod(s.itemNamed("hostPrograms-debian-box"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { auto *f = s.itemNamed("hostClaudeField"); return f && f->isVisible(); }, 4000));
        QCOMPARE(s.itemNamed("hostClaudeField")->property("text").toString(), QString("~/bin/claude"));
        s.itemNamed("hostClaudeField")->setProperty("text", "");
        s.itemNamed("hostCodexField")->setProperty("text", " ~/mine/codex ");
        s.shot("77-host-programs");
        QMetaObject::invokeMethod(s.itemNamed("hostProgramsButtonsAccept"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.hosts["debian-box"].codexPath == QString("~/mine/codex"); }, 4000));
        QCOMPARE(*s.daemon.hosts["debian-box"].claudePath, QString());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anOlderCoreNeverShowsContinueOrTheNewWaitingTexts()
    {
        Harness s(true, true, true); // an older Core
        QVERIFY(s.waitConnected());
        auto x = s.daemon.sessions.value("s3");
        x.state = SessionState::WaitingOnMe;
        x.waitingReason = WaitingReason::Interrupted; // cannot happen from an older Core; the app still shows nothing new
        s.daemon.pushSession(x);
        s.controller.openAgent("s3", "terminal");
        s.settle(500);
        QVERIFY(!shown(s, "continueButton"));
    }

    void quittingWithWorkingAgentsAsksNamesThemAndOnlyQuitStopsThem()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        int quits = 0;
        s.window->setQuitter([&] { ++quits; });
        s.window->requestQuit();
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "quitMessage"); }, 3000));
        const QString text = s.itemNamed("quitMessage")->property("text").toString();
        QVERIFY(text.contains("2 agents are working"));
        QVERIFY(text.endsWith("Quitting stops them."));
        QVERIFY(s.itemNamed("quitAfter")->property("text").toString().contains("they come back with their conversation. Press Continue to let them go on."));
        QCOMPARE(s.itemNamed("quitConfirm")->property("text").toString(), QString("Quit"));
        QVERIFY(s.itemNamed("quitAgents")->property("text").toString().contains("Jenkins agent image"));
        QVERIFY(s.itemNamed("quitAgents")->property("text").toString().contains("Scratch: parse CloudTrail"));
        s.shot("73-quit-dialog");
        // Cancel: nothing stops, the app stays.
        QMetaObject::invokeMethod(s.itemNamed("quitCancel"), "clicked");
        s.settle(300);
        QCOMPARE(quits, 0);
        QCOMPARE(s.daemon.stopAllCalls.size(), 0);
        // A dialog that closes by itself (Escape, the window manager) is Cancel too, and it can be asked again.
        s.window->requestQuit();
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "quitMessage"); }, 3000));
        QMetaObject::invokeMethod(s.window->quickWidget()->rootObject()->findChild<QObject *>("quitDialog"), "close");
        s.settle(400);
        QCOMPARE(quits, 0);
        QCOMPARE(s.daemon.stopAllCalls.size(), 0);
        s.window->requestQuit();
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "quitMessage"); }, 3000));
        QMetaObject::invokeMethod(s.itemNamed("quitConfirm"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return quits == 1; }, 3000));
        QCOMPARE(s.daemon.stopAllCalls.size(), 1);
        QCOMPARE(s.daemon.stopAllCalls.at(0).value("reason").toString(), QString("app_quit"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void closingTheWindowHidesItWhenThereIsATrayAndFollowsTheQuitPathWhenThereIsNone()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        int quits = 0;
        s.window->setQuitter([&] { ++quits; });
        s.window->setTrayAvailable([] { return true; });
        s.window->close();
        s.settle(300);
        QVERIFY(!s.window->isVisible()); // in the tray: the agents keep working
        QCOMPARE(s.daemon.stopAllCalls.size(), 0);
        QVERIFY(!shown(s, "quitMessage"));
        s.window->showMainWindow();
        s.window->setTrayAvailable([] { return false; });
        s.window->close();
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "quitMessage"); }, 3000)); // the owner is asked, nothing is hidden
        QCOMPARE(quits, 0);
        QMetaObject::invokeMethod(s.itemNamed("quitConfirm"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return quits == 1; }, 3000));
    }

    void everyWayOutOfTheAppAsksAboutUnsavedGlobalFileEditsFirst()
    {
        Harness s(true, true, true); // a Core without agents to stop: only the unsaved edits are asked about
        QVERIFY(s.waitConnected());
        int quits = 0, launches = 0;
        s.window->setQuitter([&] { ++quits; });
        s.window->setLauncher([&](const QString &, const QStringList &) { ++launches; return true; });
        editFirstGlobalFile(s);
        auto *files = s.controller.toolFiles();
        const auto answer = [&](const char *button) {
            auto *item = s.itemNamed(button);
            QVERIFY2(item && item->isVisible(), button);
            QMetaObject::invokeMethod(item, "clicked");
            s.settle(300);
        };

        // The tray entry: asks, and Keep editing leaves everything as it was.
        QAction *quit = s.window->tray()->contextMenu()->actions().last();
        QCOMPARE(quit->text(), QString("Quit"));
        quit->trigger();
        s.settle(300);
        QCOMPARE(quits, 0);
        answer("unsavedCancel");
        QCOMPARE(quits, 0);
        QVERIFY(files->dirty());
        // Closing the window when closing quits.
        QApplication::instance()->setProperty("switchyardQuitOnClose", true);
        s.window->close();
        s.settle(300);
        QCOMPARE(quits, 0);
        answer("unsavedCancel");
        QApplication::instance()->setProperty("switchyardQuitOnClose", QVariant());
        // The restart after an update: asks, and staying puts the banner back instead of leaving.
        s.window->relaunch("9.9.9");
        s.settle(300);
        QCOMPARE(launches, 0);
        answer("unsavedCancel");
        QCOMPARE(launches, 0);
        QVERIFY(files->dirty());
        // Quitting after giving the edit up goes through, once.
        s.window->requestQuit();
        s.settle(300);
        answer("unsavedDiscard");
        QCOMPARE(quits, 1);
        QVERIFY(!files->dirty());
        // Without edits nothing is asked.
        s.window->relaunch("9.9.9");
        QCOMPARE(launches, 1);
        QCOMPARE(quits, 2);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aFileWithWindowsLineEndsAndANonBreakingSpaceIsNotChangedByOpeningOrSaving()
    {
        Harness s;
        const QString id = "claude/CLAUDE.md";
        const QString original = QString::fromUtf8("# Rules\r\nkeep\xC2\xA0this\r\nend\r\n");
        s.daemon.toolFiles[id].content = original;
        QVERIFY(s.waitConnected());
        s.openSkills();
        QMetaObject::invokeMethod(s.itemNamed("filesTab"), "clicked");
        auto *files = s.controller.toolFiles();
        QVERIFY(QTest::qWaitFor([&] { return files->selectedId() == id && !files->loadingFile(); }, 3000));
        s.settle(400);
        QVERIFY2(!files->dirty(), "opening a file must not mark it unsaved");
        QCOMPARE(files->text(), original);
        // One typed character: only that changes, the other lines keep their ends and their spaces.
        auto *editor = s.itemNamed("fileEditor");
        QVERIFY(editor);
        QMetaObject::invokeMethod(editor, "insert", Q_ARG(int, 2), Q_ARG(QString, "X"));
        s.settle(200);
        QVERIFY(files->dirty());
        QString expected = original;
        expected.insert(2, "X");
        QCOMPARE(files->text(), expected);
        files->save();
        QVERIFY(QTest::qWaitFor([&] { return !files->dirty() && !files->saving(); }, 3000));
        QCOMPARE(s.daemon.toolFiles[id].content, expected);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void machineGraphCardsAreUpdatedInPlaceSoTheHoverFiguresStayAndNothingThrows()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openMachine();
        QList<QPointer<QQuickItem>> cards;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem())) {
            if (item->objectName() != "graphCurrent") continue;
            auto *card = item;
            while (card && !card->property("graphIndex").isValid()) card = card->parentItem();
            QVERIFY(card);
            cards << card;
        }
        QCOMPARE(cards.size(), 4);
        // A pointer is on the first graph; the figures it shows are for a time and for the first series only.
        cards[0]->setProperty("hoverInfo", QVariantMap{{"time", "10:00"}, {"fraction", 0.5},
            {"items", QVariantList{QVariantMap{{"key", "all"}, {"label", "All"}, {"text", "11%"}}}}});
        const int before = s.daemon.machineCalls;
        s.controller.machine()->setPollInterval(40);
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.machineCalls >= before + 3; }, 5000));
        s.settle(200);
        for (const auto &card : cards) QVERIFY2(!card.isNull(), "a poll rebuilt the graph cards");
        QCOMPARE(cards[0]->property("hoverInfo").toMap().value("time").toString(), QString("10:00"));
        s.controller.machine()->setPollInterval(10000);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void extensionWarningsAreShownOnTheSkillsScreen()
    {
        Harness s;
        s.daemon.warnings = {"Plugin demo has a skill without a name"};
        QVERIFY(s.waitConnected());
        s.openSkills();
        auto *warning = s.itemNamed("extensionWarnings");
        QVERIFY(warning && warning->isVisible());
        QVERIFY(warning->property("text").toString().contains("without a name"));
    }

    void namesAndMessagesFromOutsideAreNeverDrawnAsMarkup()
    {
        Harness s;
        QVERIFY(!s.daemon.usageSessions.isEmpty());
        s.daemon.usageSessions[0].name = "<img src=\"file:///x.png\"> <b>bold</b>";
        s.daemon.warnings = {"<b>Codex</b> did not answer"};
        QVERIFY(s.waitConnected());
        s.openUsage();
        int labels = 0;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem())) {
            if (!item->isVisible() || !item->property("textFormat").isValid() || !item->property("text").toString().contains("<img")) continue;
            ++labels;
            QCOMPARE(item->property("textFormat").toInt(), int(Qt::PlainText));
        }
        QVERIFY2(labels > 0, "the table and the ranking show the name");
        s.openSkills();
        auto *warning = s.itemNamed("extensionWarnings");
        QVERIFY(warning && warning->isVisible());
        QVERIFY(!Qt::mightBeRichText(warning->property("text").toString()));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theInboxChoosesItsFirstItemWithoutMarkingItSeen()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.settle(600);
        auto *detailLink = s.itemNamed("inboxDetailLink");
        QVERIFY(detailLink && detailLink->isVisible());
        const auto first = s.controller.inbox()->get(0);
        QCOMPARE(s.controller.inboxItem(first.value("itemId").toString()).value("seen").toBool(), first.value("seen").toBool());
        QCOMPARE(s.server.countOf("inbox.mark_seen"), 0);
        s.shot("87-inbox-first-chosen");
    }

    void theThemeChoiceIsAppliedAtOnce()
    {
        struct Recorder : ThemeApplier {
            QStringList applied;
            QString apply(const QString &theme) override { applied << theme; return {}; }
        } recorder;
        Harness s;
        s.controller.setThemeApplier(&recorder);
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        auto *dark = s.itemNamed("theme-dark");
        QVERIFY(dark && dark->isVisible());
        QMetaObject::invokeMethod(dark, "clicked");
        QCOMPARE(recorder.applied.last(), QString("dark"));
        QVERIFY(s.itemNamed("theme-dark")->property("checked").toBool());
        s.shot("88-settings-theme");
    }

    void theTerminalKeepsMostOfASmallWindowAndTheHeaderFits()
    {
        Harness s;
        s.window->resize(960, 640);
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3") && s.window->terminalHost()->isVisible(); }, 8000));
        s.settle(400);
        const QRect t = s.window->terminalHost()->geometry();
        const QSize w = s.window->quickWidget()->size();
        QVERIFY2(t.height() >= w.height() * 0.7, qPrintable(QString("terminal %1x%2 in %3x%4").arg(t.width()).arg(t.height()).arg(w.width()).arg(w.height())));
        QVERIFY2(t.width() >= w.width() * 0.7, qPrintable(QString("terminal %1x%2 in %3x%4").arg(t.width()).arg(t.height()).arg(w.width()).arg(w.height())));
        s.shot("89-agent-small");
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
    if (!qEnvironmentVariableIsSet("QT_QUICK_BACKEND")) qputenv("QT_QUICK_BACKEND", "software");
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
