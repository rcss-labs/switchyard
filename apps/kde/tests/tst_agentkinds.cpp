// The kinds of agent Core knows (docs/api.md "Agent kinds" and "OpenCode"): their names and abilities, a kind the app
// does not know, and what the screens say about OpenCode. Pictures go to $SY_SCREENSHOT_DIR when it is set.
#include <QAccessible>
#include <QApplication>
#include <QFile>
#include <QIcon>
#include <QQuickItem>
#include <QQuickStyle>
#include <QTemporaryDir>
#include <QtTest>

#include "app/appcontroller.h"
#include "app/mainwindow.h"
#include "app/terminalslot.h"
#include "app/terminalhost.h"
#include "app/themeapplier.h"
#include "models/agentkinds.h"
#include "models/noticeplan.h"
#include "models/question.h"
#include "models/templates.h"
#include "testing/fakedaemon.h"
#include "testing/fakeserver.h"

using namespace sy;

static const auto kBlind = QStringLiteral("Switchyard cannot see what this agent does. It runs; answer it in its terminal.");
static const auto kUnsent = QStringLiteral("Switchyard cannot see what this agent does. Your first message was not sent: type it in its terminal.");
static const auto kModel = QStringLiteral("OpenCode uses its own default model.");
static const auto kNotYet = QStringLiteral("Not yet for OpenCode: limits, search, steps.");
static const auto kAsksLess = QStringLiteral("OpenCode runs commands and edits files without asking, unless your OpenCode configuration says otherwise.");

static QList<QQuickItem *> visualItems(QQuickItem *root)
{
    QList<QQuickItem *> out;
    for (auto *child : root->childItems()) { out << child; out << visualItems(child); }
    return out;
}

struct Harness {
    QTemporaryDir dir;
    FakeServer server{dir.filePath("core.sock")};
    FakeDaemon daemon{server};
    AppController controller;
    std::unique_ptr<MainWindow> window;
    explicit Harness(bool openCode = true, const std::function<void(FakeDaemon &)> &before = {})
    {
        daemon.seedDemo();
        if (openCode) daemon.seedOpenCode();
        if (before) before(daemon);
        daemon.attachArgv = {"sh", "-c", "exec sleep 100000"};
        server.listen();
        controller.client()->setReconnectDelays(50, 200);
        window = std::make_unique<MainWindow>(&controller);
        window->resize(1360, 860);
        window->show();
        controller.connectToCore(server.socketPath());
    }
    bool connected() { return QTest::qWaitFor([&] { return controller.connectionState() == "connected" && controller.agentCount() > 0; }, 30000); }
    QQuickItem *mainView() { return window->quickWidget()->rootObject()->findChild<QQuickItem *>("mainView"); }
    void settle(int ms = 250) { QTest::qWait(ms); }
    QQuickItem *item(const QString &name)
    {
        for (auto *i : visualItems(window->quickWidget()->quickWindow()->contentItem()))
            if (i->objectName() == name) return i;
        return window->quickWidget()->rootObject()->findChild<QQuickItem *>(name);
    }
    bool shown(const QString &name) { auto *i = item(name); return i && i->isVisible(); }
    QString text(const QString &name) { auto *i = item(name); return i && i->isVisible() ? i->property("text").toString() : QString(); }
    void call(const char *function) { QMetaObject::invokeMethod(mainView(), function); settle(400); }
    void openSettings(const QString &name) { QMetaObject::invokeMethod(mainView(), "openSettings", Q_ARG(QVariant, name)); settle(500); }
    void newAgent() { QMetaObject::invokeMethod(mainView(), "newAgent", Q_ARG(QVariant, QVariant())); settle(600); }
    void openAgent(const QString &id) { controller.selectAgent(id); settle(400); }
    QStringList model(const QString &name) { auto *i = item(name); return i ? i->property("model").toStringList() : QStringList(); }
    void choose(const QString &name, int index)
    {
        auto *box = item(name);
        QVERIFY2(box, qPrintable(name));
        box->setProperty("currentIndex", index);
        QMetaObject::invokeMethod(box, "activated", Q_ARG(int, index));
        settle(250);
    }
    void scrollTo(const QString &name)
    {
        auto *target = item(name);
        QQuickItem *flick = target ? target->parentItem() : nullptr;
        while (flick && flick->metaObject()->indexOfProperty("contentY") < 0) flick = flick->parentItem();
        if (!flick) return;
        const double y = flick->property("contentItem").value<QQuickItem *>()->mapFromItem(target, QPointF(0, 0)).y();
        const double most = qMax(0.0, flick->property("contentHeight").toDouble() - flick->height());
        flick->setProperty("contentY", qBound(0.0, y - 8, most));
        settle(200);
    }
    void shot(const QString &name)
    {
        const QString folder = qEnvironmentVariable("SY_SCREENSHOT_DIR");
        settle(400);
        if (folder.isEmpty()) return;
        QVERIFY2(window->grab().save(folder + "/" + name + ".png"), qPrintable(name));
    }
};

/// Whether a visible item shows this text (a label, a title).
static bool showsText(Harness &h, const QString &text)
{
    for (auto *i : visualItems(h.window->quickWidget()->quickWindow()->contentItem()))
        if (i->isVisible() && i->property("text").toString() == text) return true;
    return false;
}

/// A session as Core sends it, of any kind.
static Session sessionOf(const QString &id, const QString &agent, const QJsonObject &more = {})
{
    QJsonObject o{{"id", id}, {"name", "Tidy the billing exports"}, {"agent", agent}, {"host", "local"}, {"workspace_kind", "scratch"},
                  {"path", "/home/sam/switchyard/scratch/" + id}, {"state", "running"},
                  // Of today: an agent that nobody used for days sleeps and has no terminal.
                  {"created_at", QDateTime::currentDateTimeUtc().toString(Qt::ISODate)}};
    for (auto it = more.begin(); it != more.end(); ++it) o.insert(it.key(), it.value());
    return *Session::fromJson(o);
}

static void add(Harness &h, const Session &s)
{
    h.daemon.sessions.insert(s.id, s);
    h.daemon.pushSession(s);
}

class TstAgentKinds : public QObject {
    Q_OBJECT
private slots:
    void anOlderCoreIsNotAskedAndTwoKindsAreOffered()
    {
        Harness h(false);
        QVERIFY(h.connected());
        h.newAgent();
        QCOMPARE(h.model("agentBox"), (QStringList{"Claude Code", "Codex"}));
        QCOMPARE(h.server.countOf("agents.kinds"), 0);
    }

    void threeKindsAreOfferedInTheTablesOrderAndTheFormSaysWhatOpenCodeLacks()
    {
        Harness h;
        QVERIFY(h.connected());
        h.newAgent();
        QTRY_COMPARE(h.model("agentBox"), (QStringList{"Claude Code", "Codex", "OpenCode"}));
        QVERIFY(!h.shown("agentKindNote"));
        QVERIFY(h.shown("remoteControl"));
        h.choose("agentBox", 2);
        QCOMPARE(h.text("agentKindNote"), kModel + "\n" + kNotYet);
        QVERIFY(!h.shown("remoteControl"));
        h.choose("agentBox", 1);
        QVERIFY(h.shown("remoteControl"));
        QCOMPARE(h.text("remoteControlHelp"), QString("Codex cannot do this for a single agent yet."));
    }

    void anOpenCodeAgentIsStartedAsOne()
    {
        Harness h;
        QVERIFY(h.connected());
        h.newAgent();
        h.choose("agentBox", 2);
        QObject *sheet = h.window->quickWidget()->rootObject()->findChild<QObject *>("agentSheet");
        QVERIFY(sheet);
        QMetaObject::invokeMethod(sheet, "send", Q_ARG(QVariant, true));
        QTRY_COMPARE(h.daemon.lastCreate.value("agent").toString(), QString("opencode"));
        QVERIFY(!h.daemon.lastCreate.contains("remote_control"));
    }

    void picturesAreNotOfferedToOpenCodeAndOtherFilesAre()
    {
        Harness h(true, [](FakeDaemon &d) { d.capabilities << "attachments"; });
        QVERIFY(h.connected());
        const QString picture = h.dir.filePath("chart.png"), notes = h.dir.filePath("notes.txt");
        QImage image(4, 3, QImage::Format_RGB32);
        image.fill(Qt::red);
        QVERIFY(image.save(picture));
        QFile file(notes);
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write("one\n");
        file.close();
        h.newAgent();
        h.choose("agentBox", 2);
        auto *chips = h.item("attachmentChips");
        QVERIFY(chips);
        QObject *files = chips->property("files").value<QObject *>();
        QVERIFY(files);
        QMetaObject::invokeMethod(files, "add", Q_ARG(QStringList, (QStringList{picture, notes})));
        QCOMPARE(files->property("paths").toStringList(), QStringList{notes});
        QTRY_COMPARE(h.text("chipInfo_0"), QString("Pictures are not passed to OpenCode"));
        h.choose("agentBox", 0);
        QCOMPARE(files->property("paths").toStringList(), (QStringList{picture, notes}));
    }

    void startingSeveralOffersTheThreeKindsAndSaysItOnce()
    {
        Harness h;
        QVERIFY(h.connected());
        QTRY_VERIFY(!h.daemon.inbox.isEmpty());
        QStringList items;
        for (const auto &i : std::as_const(h.daemon.inbox))
            if (i.sessionId.isEmpty() && items.size() < 2) items << i.id;
        QCOMPARE(items.size(), 2);
        QObject *sheet = h.window->quickWidget()->rootObject()->findChild<QObject *>("startSheet");
        QVERIFY(sheet);
        QTRY_VERIFY(h.controller.inboxModel()->rowCount() > 0);
        QMetaObject::invokeMethod(sheet, "start", Q_ARG(QVariant, items));
        h.settle(600);
        const QString box = "startAgent_" + items[0];
        QCOMPARE(h.model(box), (QStringList{"Claude Code", "Codex", "OpenCode"}));
        QVERIFY(!h.shown("startKindNote"));
        h.choose(box, 2);
        QTRY_COMPARE(h.text("startKindNote"), kModel + "\n" + kNotYet);
        QCOMPARE(h.item(box)->property("currentIndex").toInt(), 2);
    }

    void aKindTheAppDoesNotKnowKeepsItsWordAndShowsCoresName()
    {
        Harness h(true, [](FakeDaemon &d) {
            d.kinds.append(QJsonObject{{"wire", "gadget"}, {"name", "Gadget CLI"}, {"program", "gadget"},
                                       {"abilities", QJsonObject{{"answers", "smoke"}, {"flies", true}}}});
        });
        QVERIFY(h.connected());
        const Session s = sessionOf("g1", "gadget");
        QCOMPARE(s.toJson().value("agent").toString(), QString("gadget"));
        add(h, s);
        h.openAgent("g1");
        QTRY_COMPARE(h.text("headerTool"), QString("Gadget CLI"));
        h.newAgent();
        QCOMPARE(h.model("agentBox"), (QStringList{"Claude Code", "Codex", "OpenCode", "Gadget CLI"}));
        h.call("closeSheets");
        Session stopped = s;
        stopped.state = SessionState::WaitingOnMe;
        stopped.waitingReason = WaitingReason::Interrupted;
        add(h, stopped);
        QTRY_VERIFY(h.shown("continueButton"));
        QMetaObject::invokeMethod(h.item("continueButton"), "clicked");
        QTRY_COMPARE(h.daemon.continueCalls.size(), 1);
        QCOMPARE(h.daemon.continueCalls.first().value("id").toString(), QString("g1"));
    }

    void aPermissionOfOpenCodeIsYesOrNoAndNothingIsTyped()
    {
        Harness h;
        QVERIFY(h.connected());
        add(h, sessionOf("o1", "opencode"));
        Question q;
        q.id = "p1"; q.kind = "permission"; q.title = "Wants to run a command"; q.text = "List the files"; q.detail = "ls"; q.yesNo = true;
        h.daemon.ask("o1", q);
        h.openAgent("o1");
        QTRY_VERIFY(h.shown("askBar"));
        h.controller.question()->toggle();
        h.settle(400);
        const QVariantMap controls = h.controller.question()->controls();
        const QVariantList buttons = controls.value("buttons").toList();
        QCOMPARE(buttons.size(), 2);
        QCOMPARE(buttons[0].toMap().value("title").toString(), QString("Yes"));
        QCOMPARE(buttons[1].toMap().value("title").toString(), QString("No"));
        QVERIFY(!controls.value("field").toBool()); // only once or reject can be posted
        h.controller.question()->clickButton(1);
        QTRY_COMPARE(h.daemon.answers.size(), 1);
        QVERIFY(h.daemon.answers.first().value("answer").toObject().contains("no"));
        h.daemon.ask("o1", q);
        QTRY_VERIFY(h.shown("askBar"));
        h.controller.question()->clickButton(0);
        QTRY_COMPARE(h.daemon.answers.size(), 2);
        QVERIFY(h.daemon.answers.last().value("answer").toObject().contains("yes"));
        QVERIFY(h.daemon.typedAnswers.isEmpty());
    }

    // The reason is for an agent that runs or waits: a finished or reviewed one shows no such banner.
    void aDoneOrReviewedAgentShowsNoReasonBanner()
    {
        Harness h;
        QVERIFY(h.connected());
        add(h, sessionOf("o1", "opencode", {{"state", "done"}, {"failure_reason", kBlind}}));
        h.openAgent("o1");
        h.settle(300);
        QVERIFY(!h.shown("bannerMessage"));
        add(h, sessionOf("o1", "opencode", {{"state", "review"}, {"pr_url", "https://example.com/pull/1"}, {"failure_reason", kBlind}}));
        QTRY_COMPARE(h.text("bannerMessage"), QString("Draft pull request is open and waiting for review"));
    }

    void theBannerSaysThatSwitchyardCannotSeeAndGoesWithTheNextEvent()
    {
        Harness h;
        QVERIFY(h.connected());
        for (const QString &sentence : {kBlind, kUnsent}) {
            add(h, sessionOf("o1", "opencode", {{"failure_reason", sentence}}));
            h.openAgent("o1");
            QTRY_COMPARE(h.text("bannerMessage"), sentence);
            QVERIFY(!h.shown("bannerRetry"));
            add(h, sessionOf("o1", "opencode"));
            QTRY_VERIFY(!h.shown("bannerMessage"));
        }
    }

    void theFirstOpenCodeAgentIsToldAboutOnce()
    {
        Harness h;
        QVERIFY(h.connected());
        QVERIFY(!h.shown("openCodeNotice"));
        add(h, sessionOf("o1", "opencode"));
        QTRY_VERIFY(h.shown("openCodeNotice"));
        QCOMPARE(h.text("openCodeNotice"), kAsksLess);
        QMetaObject::invokeMethod(h.item("openCodeNotice"), "dismissed");
        QTRY_VERIFY(!h.shown("openCodeNotice"));
        add(h, sessionOf("o2", "opencode"));
        h.settle(400);
        QVERIFY(!h.shown("openCodeNotice"));
    }

    // The page of every OpenCode agent says that it does not ask, whichever way it was started.
    void everyOpenCodeAgentSaysThatItDoesNotAsk()
    {
        Harness h;
        QVERIFY(h.connected());
        add(h, sessionOf("o1", "opencode"));
        add(h, sessionOf("o2", "opencode", {{"host", "build"}}));
        add(h, sessionOf("c1", "claude"));
        h.openAgent("o1");
        QTRY_COMPARE(h.text("agentNotes"), kAsksLess);
        h.openAgent("o2");
        QTRY_COMPARE(h.text("agentNotes"), kAsksLess);
        h.openAgent("c1");
        h.settle(400);
        QVERIFY(!h.shown("agentNotes"));
    }

    // Who opened an agent that is not the owner's own in an app: a line after the kind's sentence, and alone for Claude Code.
    void thePageSaysWhoOpenedTheAgent()
    {
        Harness h;
        QVERIFY(h.connected());
        add(h, sessionOf("o1", "opencode", {{"opened_by", QJsonObject{{"agent", "Rotate  certificates\n"}, {"host", "local"}}}}));
        add(h, sessionOf("o2", "opencode", {{"opened_by", QJsonObject{{"host", "local"}}}}));
        add(h, sessionOf("c1", "claude", {{"opened_by", QJsonObject{{"agent", "Rotate certificates"}, {"host", "local"}}}}));
        h.openAgent("o1");
        QTRY_COMPARE(h.text("agentNotes"), kAsksLess + "\nOpened by the agent Rotate certificates");
        h.openAgent("o2");
        QTRY_COMPARE(h.text("agentNotes"), kAsksLess + "\nNot opened in the app");
        h.openAgent("c1");
        QTRY_COMPARE(h.text("agentNotes"), QString("Opened by the agent Rotate certificates"));
        h.window->resize(QSize(960, 640));
        h.openAgent("o1");
        h.shot("opencode-agent-both-lines-small");
    }

    // The terminal is a widget over its place in the scene: a bar that comes or goes above must not leave it behind.
    void theTerminalStaysUnderTheBarsThatMoveIt()
    {
        Harness h;
        QVERIFY(h.connected());
        const auto apart = [&h]() -> int {
            for (auto *i : visualItems(h.window->quickWidget()->quickWindow()->contentItem()))
                if (QByteArray(i->metaObject()->className()).startsWith("TerminalSlot") && i->isVisible() && i->height() > 8)
                    return h.window->terminalHost()->y() - h.window->quickWidget()->y() - qRound(i->mapToScene({0, 0}).y());
            return 9999;
        };
        add(h, sessionOf("o1", "opencode", {{"failure_reason", kUnsent}}));
        h.openAgent("o1");
        QTRY_VERIFY(h.shown("openCodeNotice") && h.shown("bannerMessage"));
        QTRY_VERIFY(h.window->terminalHost()->isVisible());
        h.settle(600);
        QCOMPARE(apart(), 0);
        QMetaObject::invokeMethod(h.item("openCodeNotice"), "dismissed");
        h.settle(600);
        QCOMPARE(apart(), 0);
    }

    void settingsHaveARowForOpenCode()
    {
        Harness h;
        QVERIFY(h.connected());
        h.openSettings("general");
        QTRY_COMPARE(h.text("opencodeCheckText"), QString("2.6.7 \u00b7 2 providers connected: anthropic, openrouter"));
        QCOMPARE(h.text("opencodeProgramStatusText"), QString("Found: /home/sam/.opencode/bin/opencode"));
        QVERIFY(!h.shown("opencodeLoginNote"));
        QCOMPARE(h.model("defaultAgentBox"), (QStringList{"Claude Code", "Codex", "OpenCode"}));
        auto *field = h.item("opencodePathField");
        QVERIFY(field);
        QCOMPARE(QAccessible::queryAccessibleInterface(field)->text(QAccessible::Name), QString("OpenCode program"));
        QVERIFY(field->activeFocusOnTab());
        field->setProperty("text", "~/bin/opencode");
        h.settle(300);
        QMetaObject::invokeMethod(h.item("generalSave"), "clicked");
        QTRY_COMPARE(h.daemon.settings.toJson().value("opencode_path").toString(), QString("~/bin/opencode"));
    }

    void theRowSaysThatNoProviderIsConnectedOrThatTheVersionIsOld()
    {
        Harness h(true, [](FakeDaemon &d) {
            d.hostClis["local"] = {QJsonObject{{"agent", "opencode"}, {"found", true}, {"version", "2.6.7"}, {"providers", QJsonArray{}}}};
        });
        QVERIFY(h.connected());
        h.openSettings("general");
        QTRY_COMPARE(h.text("opencodeLoginNote"), QString("No stored login. Providers in your OpenCode configuration are not listed."));
        auto *command = h.item("opencodeLoginCommand");
        QVERIFY(command && command->isVisible());
        QCOMPARE(command->property("text").toString(), QString("opencode auth login"));
        QVERIFY(command->property("selectByMouse").toBool() && command->property("selectByKeyboard").toBool());
        QVERIFY(command->activeFocusOnTab());
        h.daemon.hostClis["local"] = {QJsonObject{{"agent", "opencode"}, {"found", true}, {"version", "1.4.0"}, {"too_old", true},
                                                  {"problem", "This is OpenCode 1. Switchyard needs OpenCode 2."}}};
        h.openSettings("hosts");
        h.openSettings("general");
        QTRY_COMPARE(h.text("opencodeProblem"), QString("This is OpenCode 1. Switchyard needs OpenCode 2."));
        QVERIFY(!h.shown("opencodeLoginNote"));
    }

    void aHostsCheckShowsARowForEachKind()
    {
        Harness h(true, [](FakeDaemon &d) {
            Host box = d.hosts.value("debian-box");
            box.claudePath = QString();
            box.codexPath = QString();
            d.hosts.insert("debian-box", box);
            // An older Runner answers two.
            d.hostClis["debian-box"] = {QJsonObject{{"agent", "claude"}, {"found", true}, {"path", "/usr/bin/claude"}, {"version", "2.1.0"}},
                                       QJsonObject{{"agent", "codex"}, {"found", false}}};
        });
        QVERIFY(h.connected());
        h.openSettings("hosts");
        QTRY_VERIFY(h.shown("hostPrograms-debian-box"));
        QMetaObject::invokeMethod(h.item("hostPrograms-debian-box"), "clicked");
        h.settle(500);
        QTRY_COMPARE(h.text("hostCheck_claude"), QString("Claude Code: 2.1.0, /usr/bin/claude"));
        QCOMPARE(h.text("hostCheck_codex"), QString("Codex: not found"));
        QCOMPARE(h.text("hostCheck_opencode"), QString("OpenCode: Update Switchyard on this computer"));
        h.item("hostOpencodeField")->setProperty("text", "/opt/opencode");
        QMetaObject::invokeMethod(h.item("hostProgramsButtons"), "accepted");
        QTRY_COMPARE(h.daemon.hosts.value("debian-box").toJson().value("opencode_path").toString(), QString("/opt/opencode"));
    }

    void usageCountsOpenCodeUnderItsOwnName()
    {
        Harness h(true, [](FakeDaemon &d) {
            const QDate today = QDate::currentDate();
            d.usageSessions << UsageSession::fromJson({{"id", "o1"}, {"name", "Tidy the billing exports"}, {"agent", "opencode"}});
            UsageEntry e;
            e.day = today; e.sessionId = "o1"; e.model = "anthropic/claude-sonnet-5-5";
            e.usage.inputTokens = 1000; e.usage.outputTokens = 500; e.usage.estimatedCostUsd = 2.5;
            d.usageEntries << e;
        });
        QVERIFY(h.connected());
        h.call("openUsage");
        auto *usage = h.controller.usageHistory();
        QTRY_COMPARE(usage->property("state").toString(), QString("ready"));
        usage->setProperty("splitByModel", false);
        QStringList labels;
        for (const auto &l : usage->property("legend").toList()) labels << l.toMap().value("label").toString();
        QVERIFY2(labels.contains("OpenCode"), qPrintable(labels.join(", ")));
        QVERIFY(!labels.contains("Deleted agents"));
        QVERIFY(usage->property("notes").toStringList().contains("OpenCode's cost: As OpenCode counts it."));
    }

    // An answer word this app does not know, or a kind not in the table: nothing is answered here but "Open".
    void aNoticeOffersOnlyOpenForAKindWhoseAnswersAreNotKnown()
    {
        agent_kinds::set({KindInfo{"gadget", "Gadget CLI", "gadget", QJsonObject{{"answers", "smoke"}}}});
        Session s = sessionOf("g1", "gadget");
        s.state = SessionState::WaitingOnMe;
        s.waitingReason = WaitingReason::Terminal;
        Question q;
        q.id = "p1"; q.kind = "permission"; q.title = "Wants to run a command"; q.text = "List the files"; q.yesNo = true;
        s.question = q;
        const auto labels = [](const NoticePlan &p) { QStringList out; for (const auto &b : p.buttons) out << b.label; return out; };
        for (const AgentKind &kind : {AgentKind(QStringLiteral("gadget")), AgentKind(QStringLiteral("ghost"))}) {
            s.agent = kind;
            const NoticePlan plan = noticePlan(s, "p1", "body", true);
            QCOMPARE(labels(plan), QStringList{"Open"});
            QVERIFY(!plan.reply);
            const auto ask = askOf(s);
            QVERIFY(ask.has_value());
            const AnswerControls controls = AnswerControls::of(*ask, kind, true, false, false, AnswerDraft{});
            QVERIFY(controls.buttons.isEmpty());
            QVERIFY(!controls.hasField);
        }
        agent_kinds::set({});
    }

    void theRulesTabNamesTheFileThatAnOpenCodeAgentReads()
    {
        Harness h;
        QVERIFY(h.connected());
        add(h, sessionOf("o1", "opencode"));
        h.openAgent("o1");
        h.controller.togglePanel("rules");
        QTRY_VERIFY(showsText(h, "AGENTS.md (read by this agent)"));
        QVERIFY(showsText(h, "CLAUDE.md (other tool, for comparison)"));
        QVERIFY(!showsText(h, "CLAUDE.md (read by this agent)"));
    }

    // A reason the agent has, while it waits for the owner: both the reason and the question are on the row.
    void aReasonIsShownWhileTheAgentAsksAndTheQuestionToo()
    {
        Harness h;
        QVERIFY(h.connected());
        Question q;
        q.id = "p1"; q.kind = "permission"; q.title = "Wants to run a command"; q.text = "List the files"; q.detail = "ls"; q.yesNo = true;
        for (const WaitingReason reason : {WaitingReason::Question, WaitingReason::Terminal}) {
            Session s = sessionOf("o1", "opencode", {{"failure_reason", kBlind}});
            s.state = SessionState::WaitingOnMe;
            s.waitingReason = reason;
            s.question = q;
            add(h, s);
            h.openAgent("o1");
            QTRY_COMPARE(h.text("askReason"), kBlind);
            QTRY_VERIFY(h.shown("askBar"));
            QCOMPARE(h.item("askBar")->property("title").toString(), QString("Wants to run a command"));
        }
    }

    void aKindWhoseAnswerWordIsUnknownIsOpenOnlyHere()
    {
        Harness h(true, [](FakeDaemon &d) {
            d.kinds.append(QJsonObject{{"wire", "gadget"}, {"name", "Gadget CLI"}, {"program", "gadget"}, {"abilities", QJsonObject{{"answers", "smoke"}}}});
        });
        QVERIFY(h.connected());
        add(h, sessionOf("g1", "gadget"));
        Question q;
        q.id = "p1"; q.kind = "permission"; q.title = "Wants to run a command"; q.text = "List the files"; q.yesNo = true;
        h.daemon.ask("g1", q);
        h.openAgent("g1");
        QTRY_VERIFY(h.shown("askBar"));
        QTRY_VERIFY(h.controller.question()->canType("g1")); // the terminal is here: only the answer word keeps it open
        QTRY_VERIFY(h.controller.questions()->openOnly());
    }

    void aMessageOfAnOpenCodeAgentHasTheAnswerBox()
    {
        Harness h;
        QVERIFY(h.connected());
        add(h, sessionOf("o1", "opencode"));
        Question q;
        q.id = "m1"; q.kind = "message"; q.text = "Which branch should I push to?";
        h.daemon.ask("o1", q);
        h.openAgent("o1");
        QTRY_VERIFY(h.shown("askBar"));
        h.controller.question()->toggle();
        h.settle(400);
        QVERIFY(h.controller.question()->controls().value("field").toBool());
    }

    void aFailedKindsListKeepsTheDefaultAgentWhenAnotherSettingIsSaved()
    {
        Harness h(true, [](FakeDaemon &d) {
            d.kindsFailures = 99;
            d.settings.defaultAgent = AgentKind(QStringLiteral("opencode"));
        });
        QVERIFY(h.connected());
        h.openSettings("general");
        QTRY_VERIFY(h.shown("opencodePathField"));
        h.item("opencodePathField")->setProperty("text", "~/bin/opencode");
        h.settle(300);
        QMetaObject::invokeMethod(h.item("generalSave"), "clicked");
        QTRY_COMPARE(h.daemon.settings.toJson().value("opencode_path").toString(), QString("~/bin/opencode"));
        QCOMPARE(h.daemon.settings.toJson().value("default_agent").toString(), QString("opencode"));
    }

    void aRepositoryAndATemplateOfAKindTheAppDoesNotKnowKeepItsWord()
    {
        const auto repo = RepoConfig::fromJson(QJsonObject{{"path", "/home/sam/repo"}, {"default_agent", "smoke"}});
        QVERIFY(repo.has_value());
        QCOMPARE(repo->toJson().value("default_agent").toString(), QString("smoke"));
        Harness h(true, [](FakeDaemon &d) {
            d.seedTemplates();
            d.templates[0].insert("agent", "smoke");
        });
        QVERIFY(h.connected());
        TemplatesController *t = h.controller.templates();
        QTRY_VERIFY(t->supported() && t->list().size() == 2);
        QCOMPARE(t->get("t1").value("agent").toString(), QString("smoke"));
        t->edit("t1", "name", "Fix a ticket, again");
        t->save("t1");
        QTRY_COMPARE(h.daemon.templates.first().value("agent").toString(), QString("smoke"));
    }

    // The row of the banner is as high as its text, with 10 px above and below, however many lines that is.
    void theBannerRowFollowsItsTextInAnyNumberOfLines()
    {
        Harness h;
        QVERIFY(h.connected());
        const QString reason = QString(kBlind + QLatin1Char(' ')).repeated(6).trimmed();
        add(h, sessionOf("o1", "opencode", {{"failure_reason", reason}}));
        h.openAgent("o1");
        QTRY_COMPARE(h.text("bannerMessage"), reason);
        QQuickItem *message = h.item("bannerMessage");
        QQuickItem *banner = message;
        while (banner && !banner->property("rowHeight").isValid()) banner = banner->parentItem();
        QVERIFY(banner);
        QVERIFY(!message->property("truncated").toBool());
        QCOMPARE(qRound(banner->height()), qRound(message->implicitHeight()) + 20);
    }

    void theAgentKindsAreAskedAgainFiveSecondsAfterAFailure()
    {
        Harness h(true, [](FakeDaemon &d) { d.kindsFailures = 1; });
        QVERIFY(h.connected());
        QTRY_COMPARE_WITH_TIMEOUT(h.daemon.kindsAsked, 2, 9000);
        h.newAgent();
        QTRY_COMPARE(h.model("agentBox"), (QStringList{"Claude Code", "Codex", "OpenCode"}));
    }

    void theAgentKindsAreAskedAtMostThreeTimesAfterFailures()
    {
        Harness h(true, [](FakeDaemon &d) { d.kindsFailures = 99; });
        QVERIFY(h.connected());
        QTRY_COMPARE_WITH_TIMEOUT(h.daemon.kindsAsked, 4, 20000);
        QTest::qWait(7000);
        QCOMPARE(h.daemon.kindsAsked, 4);
    }

    void picturesOfTheFormAndTheSettings()
    {
        if (qEnvironmentVariable("SY_SCREENSHOT_DIR").isEmpty()) QSKIP("pictures only");
        const QString theme = qEnvironmentVariable("SY_COLOR_SCHEME", "light");
            for (const auto &[size, suffix] : {std::pair{QSize(1360, 860), ""}, std::pair{QSize(960, 640), "-small"}}) {
                Harness h(true, [](FakeDaemon &d) {
                    d.hostClis["debian-box"] = {QJsonObject{{"agent", "claude"}, {"found", true}, {"path", "/usr/bin/claude"}, {"version", "2.1.0"}},
                                               QJsonObject{{"agent", "codex"}, {"found", false}}};
                    Host box = d.hosts.value("debian-box");
                    box.claudePath = QString();
                    box.codexPath = QString();
                    d.hosts.insert("debian-box", box);
                });
                QVERIFY(h.connected());
                h.window->resize(size);
                h.settle(500);
                const auto name = [&](const QString &what) { return theme + "-" + what + suffix; };
                h.newAgent();
                h.choose("agentBox", 2);
                h.shot(name("start-form"));
                h.scrollTo("agentBox");
                h.shot(name("start-form-agent"));
                h.call("closeSheets");
                h.openSettings("general");
                QTRY_VERIFY(h.shown("opencodeCheckText"));
                h.scrollTo("opencodeProgramRow");
                h.shot(name("settings-programs"));
                h.scrollTo("programsCard");
                h.shot(name("settings-programs-top"));
                h.daemon.hostClis["local"] = {QJsonObject{{"agent", "opencode"}, {"found", true}, {"version", "2.6.7"}, {"providers", QJsonArray{}}}};
                h.openSettings("hosts");
                h.openSettings("general");
                QTRY_VERIFY(h.shown("opencodeLoginNote"));
                h.scrollTo("opencodeProgramRow");
                h.shot(name("settings-programs-no-login"));
                h.openSettings("hosts");
                QMetaObject::invokeMethod(h.item("hostPrograms-debian-box"), "clicked");
                QTRY_VERIFY(h.shown("hostCheck_opencode"));
                h.shot(name("host-programs"));
                QMetaObject::invokeMethod(h.item("hostProgramsButtons"), "rejected");
                h.settle(300);
                add(h, sessionOf("o1", "opencode", {{"failure_reason", kUnsent}}));
                h.openAgent("o1");
                h.shot(name("banner-blind"));
            }
    }
};

int main(int argc, char **argv)
{
    if (!qEnvironmentVariableIsSet("QT_QUICK_BACKEND")) qputenv("QT_QUICK_BACKEND", "software");
    // As in tst_qml: SY_COLOR_SCHEME=light|dark, with Breeze as a Plasma session has it.
    QTemporaryDir config;
    const QString scheme = qEnvironmentVariable("SY_COLOR_SCHEME", "light");
    const bool dark = scheme == "dark";
    if (QFile colors(QStringLiteral("/usr/share/color-schemes/") + (dark ? "BreezeDark" : "BreezeLight") + ".colors"); colors.open(QIODevice::ReadOnly)) {
        QFile out(config.filePath("kdeglobals"));
        if (out.open(QIODevice::WriteOnly))
            out.write(QByteArray("[General]\nColorScheme=") + (dark ? "BreezeDark" : "BreezeLight") + "\n[Icons]\nTheme=" + (dark ? "breeze-dark" : "breeze") + "\n\n" + colors.readAll());
        qputenv("XDG_CONFIG_HOME", config.path().toUtf8());
    }
    qputenv("XDG_DATA_HOME", config.path().toUtf8());
    qputenv("XDG_CACHE_HOME", config.path().toUtf8());
    QApplication app(argc, argv);
    QIcon::setThemeSearchPaths({QStringLiteral("/usr/share/icons")});
    QIcon::setThemeName(dark ? "breeze-dark" : "breeze");
    QApplication::setFont(QFont("Noto Sans", 10));
    QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));
    SystemAppearance desktop;
    SwitchyardSchemeApplier colours(&desktop);
    colours.apply(dark ? QStringLiteral("dark") : QStringLiteral("light"));
    registerSwitchyardQmlTypes();
    TstAgentKinds test;
    return QTest::qExec(&test, argc, argv);
}

#include "tst_agentkinds.moc"
