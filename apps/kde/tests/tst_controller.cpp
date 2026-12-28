#include <QCoreApplication>
#include <QElapsedTimer>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QTextDocument>
#include <QtTest>

#include "models/itemactions.h"
#include "models/inboxreader.h"
#include "models/templates.h"
#include "models/startplan.h"
#include "app/appcontroller.h"
#include "app/viewstate.h"
#include "client/links.h"
#include "testing/fakedaemon.h"

using namespace sy;

struct Env {
    QTemporaryDir dir;
    FakeServer server{dir.filePath("core.sock")};
    FakeDaemon daemon{server};
    AppController controller;
    explicit Env(bool olderCore = false)
    {
        if (olderCore) daemon.capabilities.clear();
        daemon.seedDemo();
        QVERIFY(server.listen());
        controller.client()->setReconnectDelays(20, 100);
        controller.connectToCore(server.socketPath());
    }
    bool connected() { return QTest::qWaitFor([&] { return controller.connectionState() == "connected" && controller.agentCount() > 0; }, 4000); }
};

static RpcResult call(AppController &c, const QString &method, const QJsonObject &params)
{
    std::optional<RpcResult> got;
    c.callRpc(method, params, [&](const RpcResult &r) { got = r; });
    QTest::qWaitFor([&] { return got.has_value(); }, 3000);
    return got.value_or(RpcResult{});
}

// Records what would be opened instead of opening it.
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

class TstController : public QObject {
    Q_OBJECT
private slots:
    void textFromOutsideIsNeverReadAsMarkupWhereTheControlHasNoTextFormat()
    {
        for (const QString text : {QStringLiteral("<b>bold</b>"), QStringLiteral("<img src=\"http://x/y.png\">"), QStringLiteral("a &lt;b&gt; c"), QStringLiteral("Could not <i>read</i>\nsecond line")}) {
            QVERIFY2(Qt::mightBeRichText(text), qPrintable(text)); // as it is, Qt would draw it as markup
            const QString shown = AppController::plainText(text);
            QVERIFY2(!Qt::mightBeRichText(shown), qPrintable(text));
            QString visible = shown;
            visible.remove(QChar(0x200B));
            QCOMPARE(visible, text); // only invisible characters were added
        }
        QCOMPARE(AppController::plainText(AppController::plainText("<b>")), AppController::plainText("<b>")); // applying it twice changes nothing
        QCOMPARE(AppController::plainText(QStringLiteral("Not available")), QStringLiteral("Not available"));
    }

    void connectingLoadsAgentsInboxHostsAndConfiguration()
    {
        Env env;
        QVERIFY(env.connected());
        QCOMPARE(env.controller.agentCount(), 7);
        QCOMPARE(env.controller.waitingCount(), 1); // s1 has only finished its turn
        QCOMPARE(env.controller.inboxUnseen(), 2);
        QCOMPARE(env.controller.hosts()->rowCount(), 2);
        QCOMPARE(env.controller.repos().size(), 1);
        QVERIFY(env.controller.loadErrors().isEmpty());
    }

    // The rows the Inbox detail draws, one word each: "section Description", "text Dev Mongo...".
    static QStringList drawn(Env &env)
    {
        QStringList out;
        for (const auto &v : env.controller.reader()->blocks()->rows()) {
            const auto row = v.toMap();
            const QString kind = row.value("kind").toString();
            out << kind + " " + row.value(kind == "section" || kind == "link" ? "title" : kind == "comment" ? "author" : "plain").toString();
        }
        return out;
    }
    static QString shownTitle(Env &env) { return env.controller.reader()->item().value("title").toString(); }

    void anOpenedItemShowsWhatIsThereAndThenTheWholeOfIt()
    {
        Env env;
        QVERIFY(env.connected());
        auto *reader = env.controller.reader();
        env.server.setHandler("inbox.open", [](const QJsonObject &) { return FakeReply::defer(); });
        reader->open("i1");
        QCOMPARE(shownTitle(env), QString("Move dev Mongo to DocumentDB"));
        QVERIFY(reader->loading());
        QVERIFY(drawn(env).at(0).startsWith("text Dev Mongo runs")); // the body, at once
        QCOMPARE(reader->item().value("chips").toList().size(), 4);
        QCOMPARE(reader->item().value("changes").toStringList().size(), 2);

        SourceItem full = env.daemon.inbox.value("i1");
        full.seen = true;
        full.changes.clear();
        QTRY_COMPARE(env.server.countOf("inbox.open"), 1);
        QVERIFY(env.server.release("inbox.open", FakeReply::ok(full.toJson())));
        QTRY_VERIFY(!reader->loading());
        QVERIFY(drawn(env).contains("section Acceptance criteria"));
        QVERIFY(drawn(env).contains("comment Omer Katz"));
        QCOMPARE(reader->item().value("facts").toList().size(), 7);
        QCOMPARE(env.controller.inboxUnseen(), 1);
        // Opening made Core forget what had changed; the owner still sees it.
        QCOMPARE(reader->item().value("changes").toStringList().size(), 2);

        // The list is read again with only the short form: the whole item stays, and nothing is asked again.
        env.controller.refreshInbox();
        env.server.pushEvent({{"type", "inbox_changed"}, {"data", QJsonObject{}}});
        QTest::qWait(200);
        QVERIFY(drawn(env).contains("section Acceptance criteria"));
        QCOMPARE(env.server.countOf("inbox.open"), 1);
    }

    void aLateAnswerForAnotherItemDoesNotReplaceTheShownOne()
    {
        Env env;
        QVERIFY(env.connected());
        auto *reader = env.controller.reader();
        const auto handler = [](const QJsonObject &) { return FakeReply::defer(); };
        env.server.setHandler("inbox.open", handler);
        reader->open("i1");
        QTRY_COMPARE(env.server.countOf("inbox.open"), 1);
        reader->open("i2");
        QTRY_COMPARE(env.server.countOf("inbox.open"), 2);
        QVERIFY(env.server.release("inbox.open", FakeReply::ok(env.daemon.inbox.value("i1").toJson())));
        QTest::qWait(150);
        QCOMPARE(shownTitle(env), QString("Review: add EKS node group autoscaling"));
        QVERIFY(!drawn(env).contains("section Acceptance criteria"));
        QVERIFY(reader->loading());
        QVERIFY(env.server.release("inbox.open", FakeReply::ok(env.daemon.inbox.value("i2").toJson())));
        QTRY_VERIFY(drawn(env).contains("section Checks"));
    }

    void anItemShownByTheAppIsNotMarkedSeenByReadingIt()
    {
        Env env;
        QVERIFY(env.connected());
        auto *reader = env.controller.reader();
        reader->show("i1"); // unseen
        QVERIFY(reader->unopened());
        reader->show("i3"); // seen: reading it changes nothing, so it is read
        QTRY_COMPARE(env.server.countOf("inbox.open"), 1);
        QCOMPARE(env.server.requests().last().second.value("id").toString(), QString("i3"));
        QCOMPARE(env.controller.inboxUnseen(), 2);
    }

    void anItemTheAppSelectedIsReadOnceItHasStayedOnScreenForAMoment()
    {
        Env env;
        QVERIFY(env.connected());
        auto *reader = env.controller.reader();
        auto opened = [&] { return env.server.countOf("inbox.open"); };
        // Dismissing several quickly: the ones selected in between are not opened.
        reader->show("i1");
        QTest::qWait(500);
        reader->show("i2");
        QTest::qWait(700);
        QCOMPARE(opened(), 0);
        // Leaving the Inbox cancels it; back again, it counts from the start.
        reader->setOnScreen(false);
        QTest::qWait(1500);
        QCOMPARE(opened(), 0);
        reader->setOnScreen(true);
        QTest::qWait(900);
        QCOMPARE(opened(), 0);
        QTRY_COMPARE_WITH_TIMEOUT(opened(), 1, 2000);
        QCOMPARE(env.server.requests().last().second.value("id").toString(), QString("i2"));
        QTRY_COMPARE(env.controller.inboxUnseen(), 1);
        // A click opens at once.
        reader->open("i1");
        QTRY_COMPARE_WITH_TIMEOUT(opened(), 2, 500);
    }

    void aSourceThatDoesNotAnswerIsSaidAndCanBeTriedAgain()
    {
        Env env;
        QVERIFY(env.connected());
        auto *reader = env.controller.reader();
        env.daemon.detailError = "Jira did not answer within 15 seconds";
        reader->open("i1");
        QTRY_COMPARE(reader->detailError(), env.daemon.detailError);
        env.daemon.detailError.clear();
        reader->open("i1");
        QTRY_VERIFY(!reader->loading() && reader->detailError().isEmpty());
    }

    void anOlderCoreOnlyMarksTheItemSeen()
    {
        Env env;
        QVERIFY(env.connected());
        env.daemon.openMethod = false;
        auto *reader = env.controller.reader();
        QSignalSpy failures(reader, &InboxReader::failed);
        reader->open("i1");
        QTRY_COMPARE(env.server.countOf("inbox.mark_seen"), 1);
        QTRY_VERIFY(!reader->loading());
        QVERIFY(reader->detailError().isEmpty());
        QVERIFY(drawn(env).at(0).startsWith("text Dev Mongo runs"));
        reader->open("i2");
        QTRY_COMPARE(env.server.countOf("inbox.mark_seen"), 2);
        QCOMPARE(env.server.countOf("inbox.open"), 1); // not asked again
        QCOMPARE(failures.count(), 0);
    }

    void aSummaryIsAskedForAgainAndReadWhenItIsReady()
    {
        Env env;
        env.daemon.seedInboxSamples();
        QVERIFY(env.connected());
        auto *reader = env.controller.reader();
        reader->open("i6");
        QTRY_VERIFY(!reader->loading() && env.server.countOf("inbox.open") == 1);
        QCOMPARE(reader->item().value("digestState").toString(), QString("failed"));
        QCOMPARE(reader->item().value("digestProblem").toString(), QString("Claude Code: did not answer within 90 seconds"));
        reader->retrySummary();
        QCOMPARE(reader->item().value("digestState").toString(), QString("working"));
        QTRY_COMPARE(env.server.countOf("inbox.digest"), 1);
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("inbox.open"), 1);

        SourceItem &item = env.daemon.inbox["i6"];
        item.detail = FakeDaemon::sampleDetail("i3");
        env.server.pushEvent({{"type", "inbox_changed"}, {"data", QJsonObject{}}});
        QTRY_COMPARE(env.server.countOf("inbox.open"), 2);
        QTRY_VERIFY(drawn(env).contains("section What is asked"));
        QCOMPARE(reader->item().value("digestState").toString(), QString("ready"));
    }

    void aClosedSectionOpensAndOnlyWhatChangedIsDrawnAgain()
    {
        Env env;
        QVERIFY(env.connected());
        auto *reader = env.controller.reader();
        reader->open("i3");
        QTRY_VERIFY(drawn(env).contains("section Original conversation"));
        QVERIFY(!drawn(env).contains("comment Omer Katz"));
        QSignalSpy resets(reader->blocks(), &QAbstractItemModel::modelReset);
        QSignalSpy removed(reader->blocks(), &QAbstractItemModel::rowsRemoved);
        reader->toggle("Original conversation");
        QVERIFY(drawn(env).contains("comment Omer Katz"));
        reader->open("i3"); // the same answer again: the open section stays open
        QTRY_VERIFY(!reader->loading());
        QVERIFY(drawn(env).contains("comment Omer Katz"));
        QCOMPARE(resets.count() + removed.count(), 0); // the rows above stay, so the scroll position does
    }

    void aHugeItemIsDrawnInPartsAndNothingIsLost()
    {
        Env env;
        QVERIFY(env.connected());
        QString list, table = "| n | name |\n|---|---|\n";
        for (int i = 0; i < 2000; ++i) list += QString("- item %1\n").arg(i);
        for (int i = 0; i < 1000; ++i) table += QString("| %1 | row |\n").arg(i);
        SourceItem &item = env.daemon.inbox["i1"];
        item.detail.insert("sections", QJsonArray{QJsonObject{{"title", "Description"}, {"markdown", table + "\n" + list}}});
        auto *reader = env.controller.reader();
        auto *blocks = reader->blocks();
        reader->open("i1");
        QTRY_VERIFY(!reader->loading() && drawn(env).contains("text item 1999"));
        QTRY_VERIFY(blocks->rowCount() > 0 && blocks->hidden() > 0);
        QTest::qWait(200);
        const int first = blocks->rowCount();
        QVERIFY2(first < 600, qPrintable(QString::number(first)));
        QCOMPARE(first + blocks->hidden(), int(blocks->rows().size()));

        // A table of a thousand rows is several tables, each with the heading, and every row is in one of them.
        int tableRows = 0;
        for (const auto &v : blocks->rows()) {
            const auto row = v.toMap();
            if (row.value("kind") != "table") continue;
            const QStringList cells = row.value("cells").toStringList();
            QCOMPARE(cells.mid(0, 2), QStringList({"n", "name"}));
            QVERIFY(cells.size() <= 2 * 101);
            tableRows += cells.size() / 2 - 1;
        }
        QCOMPARE(tableRows, 1000);

        // Asked for, the rest comes, part by part.
        for (int i = 0; i < 20 && blocks->hidden() > 0; ++i) { blocks->showMore(); QTest::qWait(100); }
        QTRY_COMPARE(blocks->rowCount(), int(blocks->rows().size()));
        QCOMPARE(blocks->hidden(), 0);

        // Another item, and this one again, start with the first part.
        reader->open("i2");
        reader->open("i1");
        QTest::qWait(300);
        QCOMPARE(blocks->rowCount(), first);
    }

    void afterAnAnswerFromANotificationALaterFailureIsNotTakenForTheNotifications()
    {
        Env env;
        QVERIFY(env.connected());
        Question q;
        q.id = "p1"; q.kind = "permission"; q.title = "Wants to run a command"; q.text = "Lists"; q.detail = "ls"; q.yesNo = true;
        env.daemon.ask("s3", q);
        QTRY_VERIFY(env.controller.question()->ask("s3").has_value());
        env.controller.selectAgent("s3");
        env.controller.answerFromNotice("s3", answer::yes());
        QTRY_COMPARE(env.daemon.answers.size(), 1);
        QTRY_VERIFY(!env.controller.question()->ask("s3").has_value() && !env.controller.question()->busy("s3"));

        // The next one is answered in the window, and that fails: it is said there, not in a notification.
        q.id = "p2";
        env.daemon.ask("s3", q);
        QTRY_COMPARE(env.controller.question()->ask("s3").value_or(AgentAsk{}).questionId, QString("p2"));
        env.daemon.failingAnswers.insert("s3");
        QSignalSpy notices(&env.controller, &AppController::notify);
        QSignalSpy failures(env.controller.question(), &QuestionsController::failed);
        env.controller.question()->answerAgent(answer::yes(), "s3");
        QTRY_COMPARE(failures.count(), 1);
        QCOMPARE(notices.count(), 0);
    }

    void aSessionChangedEventUpdatesTheSidebarCounts()
    {
        Env env;
        QVERIFY(env.connected());
        QSignalSpy counts(&env.controller, &AppController::countsChanged);
        env.daemon.setState("s3", SessionState::WaitingOnMe, WaitingReason::Terminal);
        QVERIFY(QTest::qWaitFor([&] { return env.controller.waitingCount() == 2; }));
        QVERIFY(counts.count() >= 1);
    }

    void aDiscardedAgentStaysOnTheListAsDoneUntilItIsRemoved()
    {
        Env env;
        QVERIFY(env.connected());
        env.controller.selectAgent("s4");
        std::optional<RpcResult> r;
        env.controller.callRpc("sessions.discard", {{"id", "s4"}}, [&](const RpcResult &x) { r = x; });
        QVERIFY(QTest::qWaitFor([&] { return env.controller.selectedAgent().value("state").toString() == "done"; }));
        QCOMPARE(env.controller.agentCount(), 7);
        QCOMPARE(env.controller.selectedAgentId(), QString("s4"));
        QVERIFY(env.controller.canRemove("s4"));
    }

    void finishedAgentsCanBeRemovedAndOthersCannot()
    {
        Env env;
        QVERIFY(env.connected());
        QVERIFY(env.controller.canRemove("s6"));  // done
        QVERIFY(env.controller.canRemove("s7"));  // failed
        QVERIFY(!env.controller.canRemove("s3")); // running
        QVERIFY(!env.controller.canRemove("s1")); // waiting on me
        QVERIFY(!env.controller.canRemove("nope"));
    }

    void removingTheOpenAgentOpensTheNextOneAndTheListForgetsIt()
    {
        Env env;
        QVERIFY(env.connected());
        env.daemon.setState("s5", SessionState::Done);
        QVERIFY(QTest::qWaitFor([&] { return env.controller.finishedAgentIds().size() == 2; }));
        const QStringList shown = env.controller.finishedAgentIds();
        env.controller.selectAgent(shown.first());
        QSignalSpy removed(&env.controller, &AppController::agentRemoved);
        env.controller.removeAgents({shown.first()});
        QVERIFY(QTest::qWaitFor([&] { return env.controller.agentCount() == 6; }));
        QCOMPARE(removed.count(), 1);
        QVERIFY(!env.daemon.sessions.contains(shown.first()));
        QCOMPARE(env.controller.selectedAgentId(), shown.last()); // the one below it, in the order shown
        QVERIFY(!env.controller.finishedAgentIds().contains(shown.first()));
    }

    void removingTheLastAgentInTheListOpensTheInbox()
    {
        Env env;
        QVERIFY(env.connected());
        env.controller.selectAgent("s7");
        env.controller.removeAgents({"s7"});
        QVERIFY(QTest::qWaitFor([&] { return env.controller.agentCount() == 6; }));
        QVERIFY(env.controller.selectedAgentId() != "s7");
        // s7 was the last one shown: the one above it opens.
        QVERIFY(!env.controller.selectedAgentId().isEmpty());
        env.controller.selectAgent("s6");
        env.controller.removeAgents({"s6"});
        QVERIFY(QTest::qWaitFor([&] { return env.controller.agentCount() == 5; }));
        QVERIFY(!env.controller.canRemove("s6"));
    }

    void anAgentWhoseProcessIsAliveIsKeptAndTheOwnerIsToldWhy()
    {
        Env env;
        QVERIFY(env.connected());
        env.daemon.liveAgentIds.insert("s7");
        QSignalSpy errors(&env.controller, &AppController::errorMessage);
        env.controller.removeAgents({"s7"});
        QVERIFY(QTest::qWaitFor([&] { return errors.count() == 1; }));
        QVERIFY(errors.first().first().toString().contains("still running"));
        QVERIFY(errors.first().first().toString().contains("Terraform state move"));
        QVERIFY(env.daemon.sessions.contains("s7"));
        QCOMPARE(env.controller.agentCount(), 7);
    }

    void anInboxItemOfARemovedAgentIsFreeToSendAgain()
    {
        Env env;
        QVERIFY(env.connected());
        env.daemon.inbox["i1"].sessionId = "s6";
        env.controller.refreshInbox();
        QVERIFY(QTest::qWaitFor([&] { return env.controller.inboxItem("i1").value("sessionId").toString() == "s6"; }));
        env.controller.removeAgents({"s6"});
        QVERIFY(QTest::qWaitFor([&] { return env.controller.inboxItem("i1").value("sessionId").toString().isEmpty(); }));
    }

    void anOlderCoreWithoutRemovingHidesTheFeature()
    {
        Env env;
        env.daemon.removeMethod = false;
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return !env.controller.removeSupported(); }));
        QVERIFY(!env.controller.canRemove("s6"));
        // The probe asks with no agent named: it changed nothing.
        QCOMPARE(env.controller.agentCount(), 7);
    }

    void aCurrentCoreIsProbedWithoutChangingAnything()
    {
        Env env;
        QVERIFY(env.connected());
        QTest::qWait(200);
        QVERIFY(env.controller.removeSupported());
        QCOMPARE(env.controller.agentCount(), 7);
    }

    void theQuestionNamesTheAgentOrTheNumberAndSaysFilesStay()
    {
        Env env;
        FakeOpener opener;
        opener.folders << "/home/sam/IdeaProjects/infra-wt/s6";
        env.controller.setLinkOpener(&opener);
        QVERIFY(env.connected());
        const auto one = env.controller.removalPrompt({"s6"});
        QCOMPARE(one.value("title").toString(), QString("Remove \"Rotate Packer base AMI\" from the list?"));
        QVERIFY(one.value("message").toString().contains("Its files are not deleted."));
        QVERIFY(one.value("message").toString().contains("The folder stays at /home/sam/IdeaProjects/infra-wt/s6."));
        const auto gone = env.controller.removalPrompt({"s7"}); // its folder no longer exists: nothing to say about it
        QVERIFY(!gone.value("message").toString().contains("stays"));
        const auto many = env.controller.removalPrompt({"s6", "s7"});
        QCOMPARE(many.value("title").toString(), QString("Remove 2 finished agents from the list?"));
        QVERIFY(many.value("message").toString().contains("Their files are not deleted."));
    }

    // ---- direct terminal (docs/api.md "Direct terminal") ----

    void theAppRegistersAsATerminalHostAndTellsWhichAgentIsOnScreen()
    {
        Env env;
        QVERIFY(env.connected());
        QVERIFY(env.controller.directTerminal());
        QTRY_COMPARE(env.daemon.registered.size(), 1);
        const QString clientId = env.daemon.registered.last().value("client_id").toString();
        QVERIFY(!clientId.isEmpty());
        QCOMPARE(clientId, env.controller.clientId());
        env.controller.selectAgent("s3");
        QTRY_COMPARE(env.daemon.registered.size(), 2); // registering again only updates what is on screen
        QCOMPARE(env.daemon.registered.last().value("client_id").toString(), clientId);
        QCOMPARE(env.daemon.registered.last().value("on_screen").toString(), QString("s3"));
    }

    void anOlderCoreWithoutTheCapabilityIsNeverAskedForTerminals()
    {
        Env env(true); // an older Core
        QVERIFY(env.connected());
        QVERIFY(!env.controller.directTerminal());
        env.controller.selectAgent("s3");
        QTest::qWait(150);
        QCOMPARE(env.server.countOf("terminals.register"), 0);
    }

    // After the update Core comes back as the new version while this app still runs: it registers with that Core as a
    // terminal host, Core offers it an agent, and the agent starts here just before the app restarts. Once the app knows
    // it is being replaced it no longer registers.
    void anAppThatIsBeingReplacedByAnUpdateDoesNotRegisterAsATerminalHostWithTheNewCore()
    {
        Env env;
        env.controller.setAppVersion("0.1.0");
        env.controller.setExecutablePath("/opt/switchyard/bin/switchyard");
        env.daemon.offerUpdate("0.2.0");
        env.daemon.updateStepMs = 60;
        env.daemon.restartGapMs = 150;
        QVERIFY(env.connected());
        QTRY_COMPARE(env.daemon.registered.size(), 1);
        QTRY_VERIFY(env.controller.updateInfo().value("canInstall").toBool());
        QSignalSpy relaunch(&env.controller, &AppController::relaunchRequested);
        env.controller.installUpdate();
        env.controller.confirmQuit(); // working agents: the owner agrees that the update stops them
        QVERIFY(QTest::qWaitFor([&] { return relaunch.count() == 1; }, 8000));
        QTest::qWait(400); // the new Core has been connected for a while by now
        QCOMPARE(env.daemon.registered.size(), 1);
    }

    void anInstallThatDidNotHappenGivesTheTerminalHostBackToThisApp()
    {
        Env env;
        env.controller.setAppVersion("0.1.0");
        env.controller.setExecutablePath("/opt/switchyard/bin/switchyard");
        env.daemon.offerUpdate("0.2.0");
        env.daemon.updateStepMs = 40;
        env.daemon.installOutcome = "cancelled";
        QVERIFY(env.connected());
        QTRY_COMPARE(env.daemon.registered.size(), 1);
        QTRY_VERIFY(env.controller.updateInfo().value("canInstall").toBool());
        env.controller.installUpdate();
        env.controller.confirmQuit();
        QTRY_VERIFY2(!env.controller.updateInfo().value("error").toString().isEmpty(), "the install should have been refused");
        // Core is still the old one and this app stays: it must be a host for the agents of this Core.
        env.controller.selectAgent("s3");
        QTRY_VERIFY(env.daemon.registered.size() >= 2);
    }

    void terminalWantedIsPassedOnPerSession()
    {
        Env env;
        QVERIFY(env.connected());
        QSignalSpy wanted(&env.controller, &AppController::terminalWanted);
        env.daemon.wantTerminal("s3");
        QTRY_COMPARE(wanted.size(), 1);
        QCOMPARE(wanted.at(0).at(0).toString(), QString("s3"));
        QCOMPARE(env.controller.agentModel()->find("s3")->terminal, TerminalStatus::Wanted);
    }

    void quitWithWorkingAgentsAsksAndNamesThem()
    {
        Env env;
        QVERIFY(env.connected());
        QSignalSpy asked(&env.controller, &AppController::quitAsked);
        bool proceeded = false, cancelled = false;
        env.controller.askQuit([&] { proceeded = true; }, [&] { cancelled = true; });
        QCOMPARE(asked.size(), 1);
        const auto names = asked.at(0).at(0).toStringList();
        QVERIFY(names.contains("Jenkins agent image") && names.contains("Scratch: parse CloudTrail")); // the running agents of the demo
        QVERIFY(!names.contains("Terraform state move")); // failed, not working
        QVERIFY(!names.contains("Tune ALB health checks")); // waiting on the owner, not working
        QVERIFY(!proceeded);
        QCOMPARE(env.daemon.stopAllCalls.size(), 0); // nothing stops before the owner says so
        env.controller.confirmQuit();
        QTRY_VERIFY(proceeded);
        QCOMPARE(env.daemon.stopAllCalls.size(), 1);
        QCOMPARE(env.daemon.stopAllCalls.at(0).value("reason").toString(), QString("app_quit"));
        QVERIFY(!cancelled);
    }

    void cancellingTheQuitStopsNothing()
    {
        Env env;
        QVERIFY(env.connected());
        bool proceeded = false, cancelled = false;
        env.controller.askQuit([&] { proceeded = true; }, [&] { cancelled = true; });
        env.controller.cancelQuit();
        QVERIFY(cancelled && !proceeded);
        QTest::qWait(100);
        QCOMPARE(env.daemon.stopAllCalls.size(), 0);
        env.controller.confirmQuit(); // an answer with no question changes nothing
        QTest::qWait(100);
        QVERIFY(!proceeded);
    }

    void quitWithNobodyWorkingStopsTheRunsWithoutAskingAndThenGoes()
    {
        Env env;
        QVERIFY(env.connected());
        for (const QString id : {"s3", "s4"}) env.daemon.setState(id, SessionState::Done);
        QTRY_VERIFY(env.controller.agentModel()->find("s3")->state == SessionState::Done && env.controller.agentModel()->find("s4")->state == SessionState::Done);
        QSignalSpy asked(&env.controller, &AppController::quitAsked);
        bool proceeded = false;
        env.controller.askQuit([&] { proceeded = true; });
        QTRY_VERIFY(proceeded);
        QCOMPARE(asked.size(), 0);
        QCOMPARE(env.daemon.stopAllCalls.size(), 1);
    }

    void quitWaitsForStopAllAtMostTenSeconds()
    {
        Env env;
        QVERIFY(env.connected());
        env.daemon.stopAllDefer = true; // Core never answers
        env.controller.setQuitWaitMs(200); // the real limit is 10000
        bool proceeded = false;
        env.controller.askQuit([&] { proceeded = true; });
        env.controller.confirmQuit();
        QTest::qWait(100);
        QVERIFY(!proceeded); // still waiting for Core
        QTRY_VERIFY_WITH_TIMEOUT(proceeded, 2000);
        QCOMPARE(AppController::kQuitWaitMs, 10000);
    }

    void anOlderCoreQuitsAsItAlwaysDid()
    {
        Env env(true); // an older Core
        QVERIFY(env.connected());
        QSignalSpy asked(&env.controller, &AppController::quitAsked);
        bool proceeded = false;
        env.controller.askQuit([&] { proceeded = true; });
        QVERIFY(proceeded); // at once: no question, no call
        QCOMPARE(asked.size(), 0);
        QCOMPARE(env.server.countOf("runs.stop_all"), 0);
    }

    void updatingWithWorkingAgentsAsksFirstAndThenInstallsWithStopAgents()
    {
        Env env;
        QVERIFY(env.connected());
        env.daemon.offerUpdate("0.2.0");
        QTRY_VERIFY(env.controller.updateInfo().value("canInstall").toBool());
        QSignalSpy asked(&env.controller, &AppController::quitAsked);
        env.controller.installUpdate();
        QCOMPARE(asked.size(), 1);
        QCOMPARE(asked.at(0).at(1).toString(), QString("update"));
        QCOMPARE(env.server.countOf("updates.install"), 0);
        env.controller.cancelQuit();
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("updates.install"), 0);
        env.controller.installUpdate();
        env.controller.confirmQuit();
        QTRY_COMPARE(env.server.countOf("updates.install"), 1);
        QCOMPARE(env.daemon.lastInstallParams.value("stop_agents").toBool(), true);
    }

    void coreRefusingTheInstallEvenWithStopAgentsIsShownAndTheAgentsAreLeftAlone()
    {
        Env env;
        QVERIFY(env.connected());
        env.daemon.offerUpdate("0.2.0");
        QTRY_VERIFY(env.controller.updateInfo().value("canInstall").toBool());
        env.daemon.installRefusal = "An agent is still stopping.";
        env.controller.installUpdate();
        env.controller.confirmQuit();
        QTRY_COMPARE(env.daemon.lastInstallParams.value("stop_agents").toBool(), true);
        QTRY_COMPARE(env.controller.updateInfo().value("error").toString(), QString("An agent is still stopping."));
        QCOMPARE(env.daemon.stopAllCalls.size(), 0); // nothing was stopped by the app
        QVERIFY(env.controller.agentModel()->find("s3")->state != SessionState::Failed);
    }

    void updatingWithAnOlderCoreSendsTheInstallAsBefore()
    {
        Env env(true); // an older Core
        QVERIFY(env.connected());
        env.daemon.offerUpdate("0.2.0");
        QTRY_VERIFY(env.controller.updateInfo().value("canInstall").toBool());
        QSignalSpy asked(&env.controller, &AppController::quitAsked);
        env.controller.installUpdate();
        QTRY_COMPARE(env.server.countOf("updates.install"), 1);
        QCOMPARE(asked.size(), 0);
        QVERIFY(!env.daemon.lastInstallParams.contains("stop_agents"));
    }

    void interruptedAgentsShowAReasonAndContinueCallsCore()
    {
        Env env;
        QVERIFY(env.connected());
        auto s = env.daemon.sessions.value("s3");
        s.state = SessionState::WaitingOnMe;
        s.waitingReason = WaitingReason::Interrupted;
        s.interruption = Interruption{"app_quit", true, QDateTime::currentDateTimeUtc()};
        env.daemon.pushSession(s);
        env.controller.selectAgent("s3");
        QTRY_COMPARE(env.controller.selectedAgent().value("waitingReason").toString(), QString("interrupted"));
        QCOMPARE(env.controller.selectedAgent().value("interruptedWhileWorking").toBool(), true);
        env.controller.continueAgent("s3", {});
        QTRY_COMPARE(env.daemon.continueCalls.size(), 1);
        QCOMPARE(env.daemon.continueCalls.at(0).value("id").toString(), QString("s3"));
        QTRY_COMPARE(env.controller.agentModel()->find("s3")->state, SessionState::Running);
    }

    void otherAgentsAreOnePlainLineAndALongListIsCut()
    {
        QCOMPARE(sy::otherAgentsLine({}), QString());
        QCOMPARE(sy::otherAgentsLine({"A"}), QString("Another agent works in this folder too: A"));
        QCOMPARE(sy::otherAgentsLine({"A", "B"}), QString("Other agents work in this folder too: A, B"));
        QCOMPARE(sy::otherAgentsLine({"A", "B", "C", "D", "E"}), QString("Other agents work in this folder too: A, B, C and 2 more"));
    }

    void anAgentSaysWhenOthersWorkInItsFolderAndNothingIsBlocked()
    {
        Env env;
        QVERIFY(env.connected());
        auto s = env.daemon.sessions.value("s3");
        s.otherAgents = {"Rotate certificates"};
        env.daemon.pushSession(s);
        env.controller.selectAgent("s3");
        QTRY_COMPARE(env.controller.selectedAgent().value("otherAgentsNote").toString(), QString("Another agent works in this folder too: Rotate certificates"));
        env.controller.selectAgent("s1");
        QTRY_COMPARE(env.controller.selectedAgent().value("otherAgentsNote").toString(), QString());
    }

    void theSuggestionComesFromCoreAndAnOlderCoreSaysNothing()
    {
        Env env;
        QVERIFY(env.connected());
        QSignalSpy filled(env.controller.suggest(), &WorkspaceSuggestController::repositorySuggested);
        env.controller.suggest()->startForItem("i1", "claude");
        QTRY_COMPARE(filled.size(), 1);
        QCOMPARE(filled.at(0).at(0).toString(), QString("/home/sam/IdeaProjects/infra"));
        env.daemon.suggestMethod = false;
        env.controller.suggest()->startForItem("i1", "claude");
        QTRY_VERIFY(!env.controller.suggest()->looking());
        QVERIFY(env.controller.suggest()->problem().isEmpty() && env.controller.suggest()->reason().isEmpty() && env.controller.suggest()->hint().isEmpty());
    }

    void createAgentSelectsTheNewAgentAndSendsTheSheetFields()
    {
        Env env;
        QVERIFY(env.connected());
        QVariantMap request{{"name", "Try things"}, {"workspace", "scratch"}, {"agent", "codex"},
                            {"host", "local"}, {"firstPrompt", "hello"}};
        env.controller.createAgent(request);
        QVERIFY(QTest::qWaitFor([&] { return env.controller.agentCount() == 8 && !env.controller.selectedAgentId().isEmpty(); }));
        const auto sent = env.server.requests().last().second;
        for (const auto &r : env.server.requests()) if (r.first == "sessions.create") {
            QCOMPARE(r.second.value("first_prompt").toString(), QString("hello"));
            QCOMPARE(r.second.value("agent").toString(), QString("codex"));
            QCOMPARE(r.second.value("workspace").toObject().value("kind").toString(), QString("scratch"));
        }
        QCOMPARE(env.controller.selectedAgent().value("name").toString(), QString("Try things"));
    }

    void coreTellsThatAnAgentWaitsAndTheAppSaysItOnce()
    {
        Env env;
        QVERIFY(env.connected());
        QSignalSpy notified(&env.controller, &AppController::notify);
        auto s = env.daemon.sessions.value("s3");
        s.state = SessionState::WaitingOnMe;
        s.waitingReason = WaitingReason::Question;
        env.daemon.pushSession(s); // the change of state alone says nothing: Core sends the notice
        env.server.pushEvent({{"type", "notice"}, {"data", QJsonObject{{"kind", "waiting_on_you"}, {"title", "Jenkins agent image"},
                                                                     {"body", "Which branch?"}, {"session_id", "s3"}}}});
        QTRY_COMPARE(notified.size(), 1);
        QCOMPARE(notified.at(0).at(0).toString(), QString("waiting_on_you"));
        QCOMPARE(notified.at(0).at(1).toString(), QString("Jenkins agent image"));
        QCOMPARE(notified.at(0).at(2).toString(), QString("Which branch?"));
        QCOMPARE(notified.at(0).at(3).toString(), QString("s3"));
        QCOMPARE(env.controller.agentModel()->find("s3")->state, SessionState::WaitingOnMe);
    }

    void sourcedAgentsLinkTheInboxItem()
    {
        Env env;
        QVERIFY(env.connected());
        env.controller.createAgent({{"workspace", "worktree"}, {"repoPath", "/repo"}, {"sourceItemId", "i2"}, {"name", "Review"}});
        QVERIFY(QTest::qWaitFor([&] { return env.controller.agentCount() == 8; }));
        for (const auto &r : env.server.requests()) if (r.first == "sessions.create") {
            QCOMPARE(r.second.value("source_item_id").toString(), QString("i2"));
            QCOMPARE(r.second.value("workspace").toObject().value("repo_path").toString(), QString("/repo"));
        }
    }

    void selectedAgentCarriesDerivedFieldsForTheHeader()
    {
        Env env;
        QVERIFY(env.connected());
        env.controller.selectAgent("s1");
        const auto a = env.controller.selectedAgent();
        QCOMPARE(a.value("stateLabel").toString(), QString("Waiting on me"));
        QCOMPARE(a.value("sourceTitle").toString(), QString("Move dev Mongo to DocumentDB"));
        QCOMPARE(a.value("isScratch").toBool(), false);
    }

    void openAgentSelectsItAndOpensThePanelAskedFor()
    {
        Env env;
        QVERIFY(env.connected());
        QSignalSpy changed(&env.controller, &AppController::panelChanged);
        env.controller.openAgent("s2", "info");
        QCOMPARE(env.controller.selectedAgentId(), QString("s2"));
        QCOMPARE(env.controller.panel(), QString("info"));
        QCOMPARE(changed.count(), 1);
        env.controller.openAgent("s2", "terminal");
        QCOMPARE(env.controller.panel(), QString());
    }

    void aPanelIsToggledByItsNameAndEveryAgentStartsAtItsTerminal()
    {
        Env env;
        QVERIFY(env.connected());
        env.controller.togglePanel("diff");
        QCOMPARE(env.controller.panel(), QString()); // no agent on screen
        env.controller.selectAgent("s2");
        env.controller.togglePanel("diff");
        env.controller.togglePanel("rules");
        QCOMPARE(env.controller.panel(), QString("rules"));
        env.controller.togglePanel("rules");
        QCOMPARE(env.controller.panel(), QString());
        env.controller.togglePanel("brief");
        env.controller.selectAgent("s3");
        QCOMPARE(env.controller.panel(), QString());
        env.controller.selectAgent("s2");
        QCOMPARE(env.controller.panel(), QString());
        env.controller.togglePanel("brief");
        env.controller.closePanel();
        QCOMPARE(env.controller.panel(), QString());
    }

    void losingTheDaemonShowsDisconnectedAndReconnectingReloads()
    {
        Env env;
        QVERIFY(env.connected());
        env.server.dropClients();
        QVERIFY(QTest::qWaitFor([&] { return env.controller.connectionState() != "connected"; }));
        env.daemon.sessions.remove("s7");
        QVERIFY(QTest::qWaitFor([&] { return env.controller.connectionState() == "connected" && env.controller.agentCount() == 6; }, 4000));
    }

    void skillsAndPluginsLoadAndRefreshWhenCoreSaysTheyChanged()
    {
        Env env;
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return !env.controller.extensions().isEmpty(); }));
        QVERIFY(env.controller.extensionsSupported());
        QCOMPARE(env.controller.marketplaces().size(), 3);
        const int before = env.controller.extensions().size();
        QJsonObject extra{{"id", "claude:skill:new"}, {"kind", "skill"}, {"agent", "claude"}, {"scope", "user"}, {"name", "new"}, {"description", "d"},
                          {"path", "/p"}, {"enabled", true}, {"can_toggle", true}, {"can_remove", true}, {"runs_code", QJsonArray()}};
        env.daemon.extensions.append(extra);
        env.server.pushEvent({{"type", "extensions_changed"}, {"data", QJsonObject()}});
        QVERIFY(QTest::qWaitFor([&] { return env.controller.extensions().size() == before + 1; }));
    }

    void anOldCoreWithoutExtensionsIsNotAnError()
    {
        Env env;
        env.server.setHandler("extensions.list", [](const QJsonObject &) { return FakeReply::error(error_code::MethodNotFound, "unknown method"); });
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return !env.controller.extensionsSupported(); }));
        QVERIFY(!env.controller.loadErrors().contains("extensions"));
    }

    void changingAnExtensionRespectsWhatTheCliAllows()
    {
        Env env;
        QVERIFY(env.connected());
        auto r = call(env.controller, "extensions.set_enabled", {{"id", "claude:plugin:terraform-helper"}, {"enabled", true}});
        QVERIFY2(r.ok, qPrintable(r.errorMessage));
        QVERIFY(env.daemon.extensions.at(1).value("enabled").toBool());
        r = call(env.controller, "extensions.set_enabled", {{"id", "claude:skill:brainstorming"}, {"enabled", false}}); // can_toggle is false
        QVERIFY(!r.ok);
        r = call(env.controller, "extensions.remove", {{"id", "claude:skill:brainstorming"}}); // can_remove is false
        QVERIFY(!r.ok);
        r = call(env.controller, "extensions.install", {{"agent", "claude"}, {"name", "sql-tools"}, {"marketplace", "infra-marketplace"}});
        QVERIFY(r.ok);
        QVERIFY(QTest::qWaitFor([&] {
            for (const auto &e : env.controller.extensions()) if (e.toMap().value("name") == "sql-tools") return true;
            return false;
        }));
    }

    void aFailedListShowsALoadErrorForThatArea()
    {
        Env env;
        env.server.setHandler("inbox.list", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "jira token rejected"); });
        QVERIFY(QTest::qWaitFor([&] { return env.controller.loadErrors().contains("inbox"); }, 4000));
        QVERIFY(env.controller.loadErrors().value("inbox").toString().contains("jira token rejected"));
        QVERIFY(!env.controller.loadErrors().contains("agents"));
    }

    void startCoreRunsTheCommandAndReportsItsErrorOutput()
    {
        AppController c;
        c.setCoreStartCommand({"sh", "-c", "echo 'Unit switchyard-core.service not found.' >&2; exit 5"});
        QSignalSpy changed(&c, &AppController::coreStartChanged);
        c.startCore();
        QVERIFY(c.coreStarting());
        QVERIFY(QTest::qWaitFor([&] { return !c.coreStarting(); }));
        QVERIFY(c.coreStartError().contains("not found"));
    }

    void startCoreClearsTheErrorOnSuccess()
    {
        AppController c;
        c.setCoreStartCommand({"sh", "-c", "exit 0"});
        c.startCore();
        QVERIFY(QTest::qWaitFor([&] { return !c.coreStarting(); }));
        QVERIFY(c.coreStartError().isEmpty());
    }

    void startCoreReportsAMissingProgram()
    {
        AppController c;
        c.setCoreStartCommand({"/nonexistent/systemctl", "--user", "start", "x"});
        c.startCore();
        QVERIFY(QTest::qWaitFor([&] { return !c.coreStarting(); }));
        QVERIFY(!c.coreStartError().isEmpty());
    }

    void connectorsAreListedAndReloadedOnTheirEventWithTheSettings()
    {
        Env env;
        QVERIFY(env.connected());
        auto words = [&] { return env.controller.connectors()->cards().value("jira").toMap().value("words").toString(); };
        env.daemon.setConnector("jira", "not_set");
        QVERIFY(QTest::qWaitFor([&] { return words() == "Not connected"; }));
        env.daemon.settings.jiraEmail = "sam@acme.example";
        env.daemon.setConnector("jira", "connected");
        QVERIFY(QTest::qWaitFor([&] { return words().startsWith("Connected"); }));
        QVERIFY(QTest::qWaitFor([&] { return env.controller.settings().value("jira_email").toString() == "sam@acme.example"; }));
    }

    void aRefusedConnectorNoticeNamesItsServiceAndOpensItsCard()
    {
        Env env;
        QVERIFY(env.connected());
        QSignalSpy notified(&env.controller, &AppController::notify);
        env.server.pushEvent({{"type", "notice"}, {"data", QJsonObject{{"kind", "connector_refused"}, {"title", "GitHub is not connected any more"}, {"body", "B"}}}});
        QVERIFY(QTest::qWaitFor([&] { return notified.size() == 1; }));
        QCOMPARE(notified.at(0).at(4).toString(), "github");
        env.controller.showConnector("github");
        QCOMPARE(env.controller.section(), "settings");
        QCOMPARE(env.controller.settingsSection(), "sources");
        QCOMPARE(env.controller.connectors()->focused(), "github");
        env.controller.showConnector("onepassword");
        QCOMPARE(env.controller.settingsSection(), "credentials");
    }

    void coresWithoutConnectorsAreHandledGracefully()
    {
        QTemporaryDir dir;
        FakeServer server(dir.filePath("core.sock"));
        FakeDaemon daemon(server);
        daemon.connectorsMethod = false;
        daemon.seedDemo();
        QVERIFY(server.listen());
        AppController controller;
        controller.connectToCore(server.socketPath());
        QVERIFY(QTest::qWaitFor([&] { return controller.agentCount() > 0 && server.countOf("connectors.list") == 1; }, 4000));
        QVERIFY(QTest::qWaitFor([&] { return !controller.connectors()->supported(); }));
        QVERIFY(!controller.loadErrors().contains("connectors"));
    }

    /// Core 0.1.2 stored what `settings.save` sent as the whole of the settings.
    void savingKeepsTheOtherSettingsOfACoreThatStoresThemWhole()
    {
        QTemporaryDir dir;
        FakeServer server(dir.filePath("core.sock"));
        FakeDaemon daemon(server);
        daemon.connectMethod = false;
        daemon.seedDemo();
        daemon.settings.jiraEmail = "sam@acme.example";
        daemon.settings.pollIntervalSeconds = 600;
        QVERIFY(server.listen());
        AppController controller;
        controller.connectToCore(server.socketPath());
        QVERIFY(QTest::qWaitFor([&] { return controller.settings().value("jira_email").toString() == "sam@acme.example"; }, 4000));
        controller.saveSettings({{"jira_jql", "project = DO"}}, {});
        QVERIFY(QTest::qWaitFor([&] { return daemon.settings.jiraJql == "project = DO"; }));
        QCOMPARE(daemon.settings.jiraEmail, QString("sam@acme.example"));
        QCOMPARE(daemon.settings.pollIntervalSeconds, 600u);
    }

    void unpricedModelsAreReportedInsteadOfAZeroCost()
    {
        Env env;
        env.daemon.unpricedModels = {"claude-new-1", "gpt-x"};
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return env.controller.usageToday().value("unpricedModels").toStringList().size() == 2; }));
        QCOMPARE(env.controller.usageToday().value("unpricedModels").toStringList().first(), QString("claude-new-1"));
    }

    void inboxFilterHidesDismissedByDefault()
    {
        Env env;
        QVERIFY(env.connected());
        QCOMPARE(env.controller.inbox()->rowCount(), 3);
        std::optional<RpcResult> r;
        env.controller.callRpc("inbox.dismiss", {{"id", "i3"}}, [&](const RpcResult &x) { r = x; });
        QVERIFY(QTest::qWaitFor([&] { return env.controller.inbox()->rowCount() == 2; }));
        env.controller.setInboxFilter("", false, true);
        QCOMPARE(env.controller.inbox()->rowCount(), 3);
        env.controller.setInboxFilter("github", false, false);
        QCOMPARE(env.controller.inbox()->rowCount(), 1);
    }
    // ---- updates (docs/api.md "Updates") ----
    static bool upd(Env &env, const char *key) { return env.controller.updateInfo().value(key).toBool(); }
    static QString updText(Env &env, const char *key) { return env.controller.updateInfo().value(key).toString(); }
    static void startedOn(Env &env, const QString &appVersion)
    {
        env.controller.setAppVersion(appVersion);
        env.controller.setExecutablePath("/opt/switchyard/bin/switchyard");
    }

    void aNewVersionIsLoadedOnConnectAndFollowsUpdateChangedEvents()
    {
        Env env;
        startedOn(env, "0.1.0");
        env.daemon.offerUpdate("0.2.0", "- Faster", "https://github.com/rcss-labs/switchyard/releases/tag/v0.2.0");
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return env.controller.updateBannerVisible(); }));
        QVERIFY(env.controller.updateSupported());
        QCOMPARE(updText(env, "version"), QString("0.2.0"));
        QCOMPARE(updText(env, "releaseUrl"), QString("https://github.com/rcss-labs/switchyard/releases/tag/v0.2.0"));
        env.daemon.update.progress = 40;
        env.daemon.update.phase = UpdatePhase::Downloading;
        env.daemon.pushUpdate();
        QVERIFY(QTest::qWaitFor([&] { return env.controller.updateInfo().value("progress").toInt() == 40; }));
        QCOMPARE(updText(env, "phase"), QString("downloading"));
    }

    void anOlderCoreWithoutUpdateMethodsShowsNoUpdateUiAndNoError()
    {
        Env env;
        env.daemon.updatesMethods = false;
        QVERIFY(env.connected());
        QTest::qWait(200);
        QVERIFY(!env.controller.updateSupported());
        QVERIFY(!env.controller.updateBannerVisible());
        QVERIFY(!env.controller.loadErrors().contains("updates"));
        QCOMPARE(env.controller.updatedTo(), QString());
    }

    void theReleasePageIsOfferedOnlyWhenItIsHttps()
    {
        Env env;
        startedOn(env, "0.1.0");
        env.daemon.offerUpdate("0.2.0", "x", "http://example.com/release");
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return env.controller.updateBannerVisible(); }));
        QCOMPARE(updText(env, "releaseUrl"), QString());
        env.daemon.offerUpdate("0.2.0", "x", "javascript:alert(1)");
        QVERIFY(QTest::qWaitFor([&] { return updText(env, "releaseUrl").isEmpty() && env.controller.updateBannerVisible(); }));
        env.daemon.offerUpdate("0.2.0", "x", "HTTPS://example.com/release");
        QVERIFY(QTest::qWaitFor([&] { return !updText(env, "releaseUrl").isEmpty(); }));
    }

    void updateNowShowsProgressThenRestartsTheAppOnceWhenCoreIsNewer()
    {
        Env env(true);
        startedOn(env, "0.1.0");
        env.daemon.offerUpdate("0.2.0");
        env.daemon.updateStepMs = 60;
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return env.controller.updateBannerVisible(); }));
        QSignalSpy relaunch(&env.controller, &AppController::relaunchRequested);
        QList<int> seen;
        connect(&env.controller, &AppController::updateChanged, this, [&] { seen << env.controller.updateInfo().value("progress").toInt(); });
        env.controller.installUpdate();
        QVERIFY(QTest::qWaitFor([&] { return relaunch.count() == 1; }, 6000));
        QCOMPARE(env.daemon.lastInstallVersion, QString("0.2.0"));
        QVERIFY(seen.contains(50)); // progress was shown on the way
        QCOMPARE(relaunch.first().first().toString(), QString("0.2.0"));
        QTest::qWait(300);
        QCOMPARE(relaunch.count(), 1); // not again on later status loads
        QCOMPARE(env.controller.updatedTo(), QString()); // restarting by itself: no "restart" banner
    }

    void theAppIsNotRelaunchedTwiceForTheSameVersionEvenAcrossRuns()
    {
        QTemporaryDir dir;
        {
            Env env(true);
            ViewState view(dir.filePath("v.ini"));
            env.controller.setViewState(&view);
            startedOn(env, "0.1.0");
            env.daemon.offerUpdate("0.2.0");
            QVERIFY(env.connected());
            QSignalSpy relaunch(&env.controller, &AppController::relaunchRequested);
            env.controller.installUpdate();
            QVERIFY(QTest::qWaitFor([&] { return relaunch.count() == 1; }, 6000));
            view.sync();
        }
        // The relaunched app is still the old one (for example the files were not replaced) and the owner presses the button again.
        Env env(true);
        ViewState view(dir.filePath("v.ini"));
        env.controller.setViewState(&view);
        startedOn(env, "0.1.0");
        env.daemon.update.currentVersion = "0.1.0";
        env.daemon.offerUpdate("0.2.0");
        QVERIFY(env.connected());
        QSignalSpy relaunch(&env.controller, &AppController::relaunchRequested);
        env.controller.installUpdate();
        QVERIFY(QTest::qWaitFor([&] { return env.controller.updatedTo() == "0.2.0"; }, 6000));
        QCOMPARE(relaunch.count(), 0);
    }

    void aCoreNewerThanTheAppWithoutUpdateNowOffersARestartAndDoesNotRelaunch()
    {
        Env env;
        startedOn(env, "0.1.0");
        env.daemon.update.currentVersion = "0.2.0";
        QSignalSpy relaunch(&env.controller, &AppController::relaunchRequested);
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return env.controller.updatedTo() == "0.2.0"; }));
        QTest::qWait(200);
        QCOMPARE(relaunch.count(), 0);
        env.controller.restartSwitchyard(); // the owner pressed "Restart Switchyard"
        QCOMPARE(relaunch.count(), 1);
    }

    void restartingSwitchyardAsksFirstWhenATerminalIsOpenAndOnlyOnce()
    {
        Env env;
        startedOn(env, "0.1.0");
        env.daemon.update.currentVersion = "0.2.0";
        QSignalSpy relaunch(&env.controller, &AppController::relaunchRequested);
        QSignalSpy asked(&env.controller, &AppController::quitAsked);
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return env.controller.updatedTo() == "0.2.0"; }));
        env.controller.shells()->setOpen(env.controller.shells()->add("/work"), true);
        env.controller.restartSwitchyard(); // it ends what runs in the terminal: the owner is asked
        QCOMPARE(asked.count(), 1);
        QCOMPARE(relaunch.count(), 0);
        env.controller.cancelQuit();
        QCOMPARE(relaunch.count(), 0);
        env.controller.restartSwitchyard();
        QCOMPARE(asked.count(), 2);
        env.controller.confirmQuit();
        QCOMPARE(relaunch.count(), 1);
    }

    void versionsAreComparedAsNumbersNotText()
    {
        Env env;
        startedOn(env, "0.9.0");
        env.daemon.update.currentVersion = "0.10.0";
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return env.controller.updatedTo() == "0.10.0"; }));
        Env same;
        startedOn(same, "0.10.0");
        same.daemon.update.currentVersion = "0.9.0"; // Core older than the app: nothing to say
        QVERIFY(same.connected());
        QTest::qWait(200);
        QCOMPARE(same.controller.updatedTo(), QString());
    }

    void losingTheConnectionWhileInstallingReadsAsRestartingThenFallsBack()
    {
        Env env(true);
        startedOn(env, "0.1.0");
        env.controller.setRestartingGrace(400);
        env.daemon.offerUpdate("0.2.0");
        env.daemon.installOutcome = "hold";
        env.daemon.restartGapMs = 5000; // Core stays away
        QVERIFY(env.connected());
        env.controller.installUpdate();
        QVERIFY(QTest::qWaitFor([&] { return updText(env, "phase") == "installing"; }, 4000));
        QVERIFY(!env.controller.restarting());
        env.daemon.finishInstall(true);
        QVERIFY(QTest::qWaitFor([&] { return env.controller.connectionState() != "connected"; }));
        QVERIFY(env.controller.restarting());
        QVERIFY(QTest::qWaitFor([&] { return !env.controller.restarting(); }, 3000)); // the normal disconnected page after the grace time
        QVERIFY(env.controller.connectionState() != "connected");
    }

    void aDropWhileNotInstallingIsNotARestart()
    {
        Env env;
        QVERIFY(env.connected());
        env.server.close();
        QVERIFY(QTest::qWaitFor([&] { return env.controller.connectionState() != "connected"; }));
        QVERIFY(!env.controller.restarting());
    }

    void aCancelledInstallKeepsTheOfferWithTheErrorAndCanBeTriedAgain()
    {
        Env env(true);
        startedOn(env, "0.1.0");
        env.daemon.offerUpdate("0.2.0");
        env.daemon.installOutcome = "cancelled";
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return env.controller.updateBannerVisible(); }));
        env.controller.installUpdate();
        QVERIFY(QTest::qWaitFor([&] { return !updText(env, "error").isEmpty(); }, 4000));
        QVERIFY(env.controller.updateBannerVisible());
        QCOMPARE(updText(env, "version"), QString("0.2.0"));
        QCOMPARE(updText(env, "phase"), QString("idle"));
        env.daemon.installOutcome = "success";
        QSignalSpy relaunch(&env.controller, &AppController::relaunchRequested);
        env.controller.installUpdate(); // Try Again
        QVERIFY(QTest::qWaitFor([&] { return relaunch.count() == 1; }, 6000));
    }

    void aBlockerReplacesUpdateNow()
    {
        Env env;
        startedOn(env, "0.1.0");
        env.daemon.update.blocker = "This copy was built from source and cannot update itself.";
        env.daemon.offerUpdate("0.2.0");
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return env.controller.updateBannerVisible(); }));
        QCOMPARE(updText(env, "blocker"), env.daemon.update.blocker);
        QVERIFY(!upd(env, "canInstall"));
        env.controller.installUpdate(); // even if called, nothing starts
        QTest::qWait(150);
        QVERIFY(env.daemon.lastInstallVersion.isEmpty());
    }

    void laterHidesTheBannerUntilANewerVersionAppears()
    {
        Env env;
        startedOn(env, "0.1.0");
        env.daemon.offerUpdate("0.2.0");
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return env.controller.updateBannerVisible(); }));
        env.controller.dismissUpdate();
        QVERIFY(!env.controller.updateBannerVisible());
        env.daemon.pushUpdate(); // the same version again
        QTest::qWait(150);
        QVERIFY(!env.controller.updateBannerVisible());
        env.daemon.offerUpdate("0.3.0");
        QVERIFY(QTest::qWaitFor([&] { return env.controller.updateBannerVisible(); }));
    }

    void checkNowAsksCoreAndShowsWhenItLooked()
    {
        Env env;
        startedOn(env, "0.1.0");
        QVERIFY(env.connected());
        QVERIFY(updText(env, "lastChecked").isEmpty());
        env.controller.checkForUpdates();
        QVERIFY(QTest::qWaitFor([&] { return !updText(env, "lastChecked").isEmpty(); }));
        QCOMPARE(env.server.countOf("updates.check"), 1);
    }

    void anUpdateAvailableNoticeRaisesANotificationAndAnUnknownKindDoesNot()
    {
        Env env;
        QVERIFY(env.connected());
        QSignalSpy notify(&env.controller, &AppController::notify);
        env.daemon.pushNotice("from_the_future", "T", "B");
        env.daemon.pushNotice("update_available", "Switchyard 0.2.0 is available", "Open Switchyard to update.");
        QVERIFY(QTest::qWaitFor([&] { return notify.count() == 1; }));
        QTest::qWait(100);
        QCOMPARE(notify.count(), 1);
        QCOMPARE(notify.first().at(0).toString(), QString("update_available"));
    }

    void theUpdateCheckSettingSurvivesTheSettingsRoundTrip()
    {
        Env env;
        QVERIFY(env.connected());
        QCOMPARE(env.controller.settings().value("check_for_updates").toBool(), true);
        QVariantMap s = env.controller.settings();
        s["check_for_updates"] = false;
        std::optional<RpcResult> r;
        env.controller.callRpc("settings.save", {{"settings", QJsonObject::fromVariantMap(s)}}, [&](const RpcResult &x) { r = x; });
        QVERIFY(QTest::qWaitFor([&] { return r.has_value(); }));
        QVERIFY(r->ok);
        QCOMPARE(env.daemon.settings.checkForUpdates, false);
        QCOMPARE(env.controller.settings().value("check_for_updates").toBool(), false);
        // Saving some other field keeps it off.
        s = env.controller.settings();
        s["poll_interval_seconds"] = 300;
        r.reset();
        env.controller.callRpc("settings.save", {{"settings", QJsonObject::fromVariantMap(s)}}, [&](const RpcResult &x) { r = x; });
        QVERIFY(QTest::qWaitFor([&] { return r.has_value(); }));
        QCOMPARE(env.daemon.settings.checkForUpdates, false);
    }

    void theAgentProgramsAreLoadedOnRequestAndAfterASave()
    {
        Env env;
        QVERIFY(env.connected());
        QCOMPARE(env.controller.programsState(), QString("idle"));
        env.controller.refreshPrograms();
        QCOMPARE(env.controller.programsState(), QString("loading"));
        QVERIFY(QTest::qWaitFor([&] { return env.controller.programsState() == "ready"; }));
        auto programs = env.controller.programs();
        QCOMPARE(programs.size(), 2);
        QCOMPARE(programs.at(0).toMap().value("agent").toString(), QString("claude"));
        QCOMPARE(programs.at(0).toMap().value("source").toString(), QString("found"));
        QCOMPARE(programs.at(0).toMap().value("path").toString(), QString("/home/sam/.local/bin/claude"));

        QVariantMap s = env.controller.settings();
        s["claude_path"] = "~/bin/claude";
        QVERIFY(call(env.controller, "settings.save", {{"settings", QJsonObject::fromVariantMap(s)}}).ok);
        QVERIFY(QTest::qWaitFor([&] { return env.controller.programs().at(0).toMap().value("source").toString() == "setting"; }));
        QCOMPARE(env.controller.programs().at(0).toMap().value("path").toString(), QString("/home/sam/bin/claude"));
    }

    void aProgramThatCannotBeFoundIsReportedAsMissing()
    {
        Env env;
        env.daemon.missingPrograms = {"codex"};
        QVERIFY(env.connected());
        env.controller.refreshPrograms();
        QVERIFY(QTest::qWaitFor([&] { return env.controller.programsState() == "ready"; }));
        const auto codex = env.controller.programs().at(1).toMap();
        QCOMPARE(codex.value("source").toString(), QString("missing"));
        QVERIFY(codex.value("path").isNull() || codex.value("path").toString().isEmpty());
    }

    void aCoreWithoutAgentProgramsHidesOnlyTheStatus()
    {
        Env env;
        env.daemon.programsMethod = false;
        QVERIFY(env.connected());
        env.controller.refreshPrograms();
        QVERIFY(QTest::qWaitFor([&] { return env.controller.programsState() == "unsupported"; }));
        QVERIFY(env.controller.programs().isEmpty());
    }

    void aPathCoreRefusesComesBackAsTheMessageAndChangesNothing()
    {
        Env env;
        QVERIFY(env.connected());
        QVariantMap s = env.controller.settings();
        s["codex_path"] = "codex";
        const auto r = call(env.controller, "settings.save", {{"settings", QJsonObject::fromVariantMap(s)}});
        QVERIFY(!r.ok);
        QCOMPARE(r.errorCode, int(error_code::InvalidParams));
        QVERIFY(r.errorMessage.contains("full path"));
        QCOMPARE(env.controller.settings().value("codex_path").toString(), QString());
    }

    void anInboxLinkIsNamedBySourceAndOnlyWebAddressesOpen()
    {
        Env env;
        FakeOpener opener;
        env.controller.setLinkOpener(&opener);
        QVERIFY(env.connected());
        QCOMPARE(env.controller.linkLabel("jira", "https://example.atlassian.net/browse/DO-1"), QString("Open in Jira"));
        QCOMPARE(env.controller.linkLabel("github", "https://github.com/o/r/pull/1"), QString("Open in GitHub"));
        QCOMPARE(env.controller.linkLabel("slack", "https://w.slack.com/archives/C1/p1"), QString("Open in Slack"));
        QCOMPARE(env.controller.linkLabel("slack", ""), QString()); // Core had no permalink: no link, and no guess
        QCOMPARE(env.controller.linkLabel("slack", "slack://channel?id=C1"), QString());
        QVERIFY(!env.controller.openWebLink("file:///etc/passwd"));
        QVERIFY(!env.controller.openWebLink("javascript:alert(1)"));
        QVERIFY(opener.urls.isEmpty());
        QVERIFY(env.controller.openWebLink("https://github.com/o/r/pull/1"));
        QCOMPARE(opener.urls, QList<QUrl>({QUrl("https://github.com/o/r/pull/1")}));
    }

    void httpOpensOnlyForTheConfiguredHttpJira()
    {
        Env env;
        env.daemon.settings.jiraBaseUrl = "http://jira.internal";
        FakeOpener opener;
        env.controller.setLinkOpener(&opener);
        QVERIFY(env.connected());
        QVERIFY(QTest::qWaitFor([&] { return env.controller.settings().value("jira_base_url").toString() == "http://jira.internal"; }));
        QCOMPARE(env.controller.linkLabel("jira", "http://jira.internal/browse/DO-1"), QString("Open in Jira"));
        QCOMPARE(env.controller.linkLabel("github", "http://jira.internal/x"), QString("Open in GitHub")); // the host decides, as Core built it
        QCOMPARE(env.controller.linkLabel("jira", "http://other.example/browse/DO-1"), QString());
    }

    void anAgentOffersItsSourceLinkAndTheFolderButton()
    {
        Env env;
        QTemporaryDir work;
        env.daemon.sessions["s1"].path = work.path();
        env.daemon.sessions["s1"].host = "local";
        env.daemon.sessions["s1"].prUrl = "https://github.com/o/r/pull/9";
        FakeOpener opener;
        opener.folders = {work.path()};
        env.controller.setLinkOpener(&opener);
        QVERIFY(env.connected());
        env.controller.selectAgent("s1");
        auto a = env.controller.selectedAgent();
        QCOMPARE(a.value("sourceLinkLabel").toString(), QString("Open in Jira"));
        QCOMPARE(a.value("prLinkAllowed").toBool(), true);
        QCOMPARE(a.value("folderLabel").toString(), QString("Open folder"));
        QCOMPARE(a.value("folderEnabled").toBool(), true);

        QVERIFY(env.controller.openFolder("s1"));
        QCOMPARE(opener.urls, QList<QUrl>({QUrl::fromLocalFile(work.path())})); // no VS Code: the file manager
        QVERIFY(opener.started.isEmpty());

        opener.urls.clear();
        opener.code = "/usr/bin/code";
        a = env.controller.selectedAgent();
        QCOMPARE(a.value("folderLabel").toString(), QString("Open in VS Code"));
        QVERIFY(env.controller.openFolder("s1"));
        QCOMPARE(opener.started.size(), 1);
        QCOMPARE(opener.started.first().first, QString("/usr/bin/code"));
        QCOMPARE(opener.started.first().second, QStringList({work.path()})); // an argument list, the path as one argument
        QVERIFY(opener.urls.isEmpty());
    }

    void whatAnotherComputerCannotDoYetIsSaidOnlyForItsAgents()
    {
        Env env;
        for (auto &s : env.daemon.sessions) s.host = "local";
        env.daemon.hosts.clear();
        QVERIFY(env.connected());
        env.controller.selectAgent("s1");
        QCOMPARE(env.controller.selectedAgent().value("notYetReason").toString(), QString());
        QCOMPARE(env.controller.thisComputerNote(), QString());
        QCOMPARE(env.controller.notMeasuredNote(), QString());

        Env far;
        for (auto &s : far.daemon.sessions) s.host = "local";
        auto &s = far.daemon.sessions["s1"];
        s.host = "build-box";
        s.state = SessionState::Running;
        s.waitingReason.reset();
        Host host;
        host.name = "build-box";
        far.daemon.hosts.insert(host.name, host);
        QVERIFY(far.connected());
        far.controller.selectAgent("s1");
        QCOMPARE(far.controller.selectedAgent().value("notYetReason").toString(), QString("Not available for agents on build-box yet"));
        QTRY_COMPARE(far.controller.thisComputerNote(), QString("For this computer only. Agents on other computers do not use it."));
        QCOMPARE(far.controller.notMeasuredNote(), QString("Agents on other computers are not measured yet"));
    }

    void theFolderButtonIsOffForARemoteAgentAndForAFolderThatIsGone()
    {
        Env env;
        env.daemon.sessions["s1"].host = "debian-box";
        env.daemon.sessions["s1"].path = "/home/sam/work/s1";
        env.daemon.sessions["s2"].host = "local";
        env.daemon.sessions["s2"].path = "/home/sam/work/s2";
        FakeOpener opener;
        opener.code = "/usr/bin/code";
        opener.folders = {"/home/sam/work/s1"}; // even if the same path happens to exist here
        env.controller.setLinkOpener(&opener);
        QVERIFY(env.connected());
        env.controller.selectAgent("s1");
        auto a = env.controller.selectedAgent();
        QCOMPARE(a.value("folderEnabled").toBool(), false);
        QVERIFY(a.value("folderReason").toString().contains("debian-box"));
        QVERIFY(!env.controller.openFolder("s1"));
        env.controller.selectAgent("s2");
        a = env.controller.selectedAgent();
        QCOMPARE(a.value("folderEnabled").toBool(), false);
        QVERIFY(!a.value("folderReason").toString().isEmpty());
        QVERIFY(!env.controller.openFolder("s2"));
        QVERIFY(opener.started.isEmpty() && opener.urls.isEmpty());
    }

    void aSourceLinkThatIsNotAWebAddressIsNotOffered()
    {
        Env env;
        env.daemon.inbox["i1"].url = "file:///etc/passwd";
        env.daemon.sessions["s1"].prUrl = "javascript:alert(1)";
        QVERIFY(env.connected());
        env.controller.selectAgent("s1");
        const auto a = env.controller.selectedAgent();
        QCOMPARE(a.value("sourceLinkLabel").toString(), QString());
        QCOMPARE(a.value("prLinkAllowed").toBool(), false);
    }

    // ---- usage history, machine load, tool files, theme ----------------------------------------------
    void theThemeIsAppliedAtOnceAndRemembered()
    {
        struct Recorder : ThemeApplier {
            QStringList applied;
            QString refuse;
            QString apply(const QString &t) override { applied << t; return refuse; }
        } recorder;
        QTemporaryDir dir;
        {
            ViewState view(dir.filePath("v.ini"));
            AppController c;
            c.setViewState(&view);
            c.setThemeApplier(&recorder);
            QCOMPARE(c.theme(), QString("system"));
            c.setTheme("dark");
            QCOMPARE(recorder.applied.last(), QString("dark"));
            QCOMPARE(c.theme(), QString("dark"));
            view.sync();
        }
        ViewState again(dir.filePath("v.ini"));
        QCOMPARE(again.theme(), QString("dark"));
        recorder.applied.clear();
        AppController second;
        second.setViewState(&again);
        second.setThemeApplier(&recorder);
        QCOMPARE(second.theme(), QString("dark")); // applied at start-up, not only remembered
        QCOMPARE(recorder.applied, QStringList({"dark"}));
        recorder.refuse = "The Breeze Light colour scheme is not installed on this system.";
        second.setTheme("light");
        QVERIFY(second.themeError().contains("not installed"));
        second.setTheme("sepia"); // unknown values mean System
        QCOMPARE(second.theme(), QString("system"));
    }

    void extensionWarningsComeFromCoreAndAnOldCoreHasNone()
    {
        Env env;
        env.daemon.warnings = {"Codex did not answer, so its plugins were read from its settings. Something may be out of date."};
        QVERIFY(env.connected());
        QTRY_COMPARE(env.controller.extensionWarnings().size(), 1);
        env.daemon.warnings.clear();
        env.controller.refreshExtensions();
        QTRY_VERIFY(env.controller.extensionWarnings().isEmpty());
        env.daemon.extensionWarningsMethod = false;
        env.daemon.warnings = {"x"};
        env.controller.refreshExtensions();
        QTest::qWait(200);
        QVERIFY(env.controller.extensionWarnings().isEmpty());
        QVERIFY(env.controller.loadErrors().isEmpty());
    }

    void slowPluginListsDoNotHoldUpTheFirstLoad()
    {
        QTemporaryDir dir;
        FakeServer server{dir.filePath("core.sock")};
        FakeDaemon daemon{server};
        AppController controller;
        daemon.seedDemo();
        // Core starts the claude and codex programs for these two and can take a long time.
        server.setHandler("extensions.list", [](const QJsonObject &) { return FakeReply::defer(); });
        server.setHandler("marketplaces.list", [](const QJsonObject &) { return FakeReply::defer(); });
        QVERIFY(server.listen());
        controller.connectToCore(server.socketPath());
        QTRY_VERIFY(controller.agentCount() > 0);
        QTRY_VERIFY(controller.inbox()->count() > 0);
        QVERIFY(controller.loadErrors().isEmpty());
        QVERIFY(!controller.extensionsLoaded()); // the Skills screen says "loading", not "no plugins"
        QVERIFY(controller.extensions().isEmpty());
        QVERIFY(server.release("extensions.list", FakeReply::ok(QJsonArray{QJsonObject{{"id", "p1"}, {"name", "demo"}, {"kind", "plugin"}, {"cli", "claude"}, {"scope", "user"}, {"enabled", true}}})));
        QVERIFY(server.release("marketplaces.list", FakeReply::ok(QJsonArray())));
        QTRY_VERIFY(controller.extensionsLoaded());
        QCOMPARE(controller.extensions().size(), 1);
    }

    void theMachineScreenAsksCoreOnlyWhileItIsShown()
    {
        Env env;
        QVERIFY(env.connected());
        QTest::qWait(300);
        QCOMPARE(env.daemon.machineCalls, 0);
        env.controller.machine()->setPollInterval(50);
        env.controller.machine()->setActive(true);
        QTRY_VERIFY(env.daemon.machineCalls >= 3);
        QCOMPARE(env.controller.machine()->state(), QString("ready"));
        QCOMPARE(env.controller.machine()->graphs().size(), 4);
        env.controller.machine()->setActive(false);
        QTest::qWait(100);
        const int stopped = env.daemon.machineCalls;
        QTest::qWait(250);
        QCOMPARE(env.daemon.machineCalls, stopped);
    }

    void usageHistoryAndAMissingMethodAreShownPlainly()
    {
        Env env;
        QVERIFY(env.connected());
        env.controller.usageHistory()->setDays(7);
        QTRY_COMPARE(env.controller.usageHistory()->state(), QString("ready"));
        QTRY_COMPARE(env.daemon.usageCalls, 2); // the 7 days, and 14 for the comparison with the 7 before
        env.daemon.usageHistoryMethod = false;
        env.controller.usageHistory()->refresh();
        QTRY_COMPARE(env.controller.usageHistory()->state(), QString("unsupported"));
        QVERIFY(!env.controller.usageHistory()->error().contains("-32601"));
        QVERIFY(env.controller.loadErrors().isEmpty());
    }

    void savingAToolFileWritesItAndAConflictIsReported()
    {
        Env env;
        QVERIFY(env.connected());
        auto *files = env.controller.toolFiles();
        files->refresh();
        QTRY_VERIFY(!files->selectedId().isEmpty() && !files->loadingFile());
        QCOMPARE(files->selectedId(), QString("claude/CLAUDE.md"));
        files->setText(files->text() + "- more\n");
        files->save();
        QTRY_VERIFY(!files->dirty());
        QVERIFY(env.daemon.toolFiles["claude/CLAUDE.md"].content.endsWith("- more\n"));
        // Another program changes the file: the next save is a conflict, never an overwrite.
        env.daemon.changeToolFileOnDisk("claude/CLAUDE.md", "theirs\n");
        files->setText("mine\n");
        files->save();
        QTRY_VERIFY(files->conflict());
        QCOMPARE(env.daemon.toolFiles["claude/CLAUDE.md"].content, QString("theirs\n"));
        files->reload();
        QTRY_COMPARE(files->text(), QString("theirs\n"));
        // A refused save shows Core's own message and keeps the edit.
        env.daemon.toolSaveRefusal = "settings.json: line 3: expected a comma";
        files->setText("again\n");
        files->save();
        QTRY_COMPARE(files->saveError(), QString("settings.json: line 3: expected a comma"));
        QVERIFY(files->dirty());
    }

    void theExecutablePathIgnoresTheDeletedMarkerLinuxAddsAfterAnUpdate()
    {
        QCOMPARE(AppController::installedExecutablePath("/usr/bin/switchyard (deleted)"), QString("/usr/bin/switchyard"));
        QCOMPARE(AppController::installedExecutablePath("/usr/bin/switchyard"), QString("/usr/bin/switchyard"));
    }
    void pinsAndProjectColoursComeFromCoreAndAnOlderCoreOffersNeither()
    {
        {
            Env env;
            QVERIFY(env.connected());
            QTRY_VERIFY(env.controller.projectsSupported());
            env.controller.setPinned("s3", true);
            QTRY_VERIFY(env.controller.agentModel()->find("s3")->pinned);
            env.controller.setProjectColor("/w/infra", "blue");
            QTRY_COMPARE(env.controller.projectColor("/w/infra"), QString("blue"));
            env.controller.setProjectColor("/w/infra", {});
            QTRY_COMPARE(env.controller.projectColor("/w/infra"), QString());
            QVERIFY(env.daemon.colorCalls.last().value("color").isNull());
            // Another app's change.
            env.daemon.projectColors.insert("", "grey");
            env.server.pushEvent({{"type", "projects_changed"}, {"data", QJsonObject()}});
            QTRY_COMPARE(env.controller.projectColor(""), QString("grey"));
        }
        Env old;
        old.daemon.projectsMethod = false;
        QVERIFY(old.connected());
        QTest::qWait(150);
        QVERIFY(!old.controller.projectsSupported());
        QVERIFY(old.controller.loadErrors().isEmpty());
    }


    void aChangeIsSentOnceAndWhatWasTypedSurvives()
    {
        Env env;
        QVERIFY(env.connected());
        QJsonObject detail = env.daemon.inbox["i1"].detail;
        QJsonArray actions = detail.value("actions").toArray();
        actions << QJsonObject{{"id", "log"}, {"label", "Log time"}, {"input", "duration"}}
                << QJsonObject{{"id", "watch"}, {"label", "Watch & follow"}, {"input", "none"}};
        detail.insert("actions", actions);
        env.daemon.inbox["i1"].detail = detail;
        InboxReader *reader = env.controller.reader();
        ItemActions *items = env.controller.itemActions();
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 0);
        reader->open("i1");
        QTRY_VERIFY(!reader->item().value("actions").toList().isEmpty());
        QStringList offered;
        for (const auto &a : reader->item().value("actions").toList()) offered << a.toMap().value("id").toString() + ':' + a.toMap().value("label").toString();
        // An input this app does not know is left out; "&" from outside makes no shortcut.
        QCOMPARE(offered, QStringList({"status:Status", "assign:Assign", "comment:Comment", "watch:Watch \uFF06 follow"}));

        items->setDraft("i1", "Found it: the gateway & the limit");
        env.daemon.actDeferred = true;
        items->act("i1", "comment");
        items->act("i1", "comment"); // the second click of a double click
        QTRY_COMPARE(env.daemon.acts.size(), 1);
        QCOMPARE(env.daemon.acts[0].value("value").toString(), QString("Found it: the gateway & the limit"));
        QCOMPARE(items->busy("i1"), QString("comment"));
        reader->open("i2");
        QCOMPARE(items->draft("i2"), QString());
        reader->open("i1");
        const int opens = env.daemon.opens;
        QVERIFY(env.server.release("inbox.act", FakeReply::error(-32012, "Jira did not answer. Look at the ticket before you try again.")));
        QTRY_COMPARE(items->error("i1"), QString("Jira did not answer. Look at the ticket before you try again."));
        QCOMPARE(items->draft("i1"), QString("Found it: the gateway & the limit"));
        QCOMPARE(items->busy("i1"), QString());
        QTRY_VERIFY(env.daemon.opens > opens); // read again, never sent again
        QCOMPARE(env.daemon.acts.size(), 1);

        env.daemon.actDeferred = false;
        items->act("i1", "comment");
        QTRY_COMPARE(items->draft("i1"), QString());
        QCOMPARE(items->error("i1"), QString());
        items->act("i1", "status", "31");
        QTRY_COMPARE(reader->item().value("status").toString(), QString("In Review"));
        QCOMPARE(env.daemon.acts.last().value("value").toString(), QString("31"));

        // A draft never takes the place of what was typed.
        items->setDraft("i1", "Mine.");
        items->draftComment("i1");
        QTRY_COMPARE(items->draft("i1"), "Mine.\n\n" + env.daemon.draftedComment);
        QCOMPARE(env.daemon.acts.size(), 3);
    }

    void templateEditsStayUntilSavedAndADeletedOneComesBackInItsPlace()
    {
        Env env;
        env.daemon.seedTemplates();
        QVERIFY(env.connected());
        TemplatesController *t = env.controller.templates();
        QTRY_VERIFY(t->supported() && t->list().size() == 2);
        auto ids = [&] { QStringList out; for (const auto &r : t->rows()) out << r.toMap().value("key").toString(); return out; };

        t->edit("t1", "name", "Fix a bug");
        t->edit("t1", "base_branch", "");
        QVERIFY(t->isUnsaved("t1"));
        QVERIFY(!t->get("t1").contains("base_branch"));
        t->reload(); // as after templates_changed: the draft stays
        QTest::qWait(100);
        QCOMPARE(t->get("t1").value("name").toString(), QString("Fix a bug"));
        const QString added = t->add({});
        t->save(added); // no name: Core refuses, and it stays to be written
        QTRY_VERIFY(!t->problem().isEmpty());
        QVERIFY(t->isUnsaved(added));
        t->edit(added, "name", "New one");
        t->save(added);
        QTRY_COMPARE(t->list().size(), 3);
        QVERIFY(!t->isUnsaved(t->selection()));

        t->remove("t1");
        QTRY_COMPARE(t->list().size(), 2);
        QCOMPARE(t->deletedName(), QString("Fix a ticket"));
        t->undoDelete();
        QTRY_COMPARE(ids().value(0), QString("t1"));
        t->move(0, 1);
        QTRY_COMPARE(env.daemon.templates.value(1).value("id").toString(), QString("t1"));

        // Import adds what is not there and changes nothing that is.
        const QString file = env.dir.filePath("templates.json");
        t->exportFile(QUrl::fromLocalFile(file));
        env.daemon.templates[0].insert("name", "Changed here");
        t->reload();
        QTRY_COMPARE(t->list().value(0).toMap().value("name").toString(), QString("Changed here"));
        const int before = int(t->list().size());
        t->importFile(QUrl::fromLocalFile(file));
        QTRY_COMPARE(t->list().size(), before + 1);
        QCOMPARE(t->list().value(0).toMap().value("name").toString(), QString("Changed here"));
        QTRY_VERIFY(t->report().startsWith("1 template added"));
    }

    void anOlderCoreOffersNoTemplates()
    {
        Env env;
        env.daemon.templatesMethod = false;
        QVERIFY(env.connected());
        QTest::qWait(100);
        QVERIFY(!env.controller.templates()->supported());
    }

    void aPullRequestIsAskedAboutOnlyWhileItsPanelIsShown()
    {
        Env env;
        env.daemon.seedPulls();
        QVERIFY(env.connected());
        PullsController *pulls = env.controller.pulls();
        QTRY_VERIFY(pulls->supported());
        QVERIFY(pulls->has("s3"));
        QVERIFY(!pulls->has("s1"));
        QCOMPARE(env.daemon.pullGets, 0);
        pulls->setPollInterval(40);
        pulls->watch("s3");
        QTRY_VERIFY(env.daemon.pullGets >= 3);
        QCOMPARE(pulls->card().value("title").toString(), QString("Send large files in parts"));
        QCOMPARE(pulls->card().value("chipText").toString(), QString("Blocked"));
        pulls->setShown(false); // the window is away
        QTest::qWait(100);
        const int then = env.daemon.pullGets;
        QTest::qWait(200);
        QCOMPARE(env.daemon.pullGets, then);
        pulls->setShown(true);
        QTRY_VERIFY(env.daemon.pullGets > then);
        pulls->unwatch("s3");
        QTest::qWait(100);
        const int closed = env.daemon.pullGets;
        QTest::qWait(200);
        QCOMPARE(env.daemon.pullGets, closed);
        // What was read earlier does not replace what is shown.
        pulls->watch("s3");
        pulls->setPollInterval(30000);
        QJsonObject old = env.daemon.pulls.value("s3");
        old.insert("fetched_at", "2026-12-23T09:00:00Z");
        old.insert("title", "Older");
        pulls->take({{"session_id", "s3"}, {"pull", old}});
        QCOMPARE(pulls->card().value("title").toString(), QString("Send large files in parts"));
        // Its four notices are shown like any other.
        QSignalSpy notices(&env.controller, &AppController::notify);
        for (const char *kind : {"pull_request_checks", "pull_request_review", "pull_request_ready", "pull_request_merged"})
            env.server.pushEvent({{"type", "notice"}, {"data", QJsonObject{{"kind", kind}, {"title", "Jenkins agent image: checks failed"}, {"body", "Lint"}, {"session_id", "s3"}}}});
        QTRY_COMPARE(notices.count(), 4);
    }

    void sendingAPullRequestsFailureTypesItIntoTheAgentsTerminal()
    {
        struct Terminals : AnswerTerminals {
            quint64 there = 1;
            QString typed;
            sy::TerminalUse used;
            sy::TerminalUse use(const QString &) const override { return used; }
            quint64 typable(const QString &) const override { return there; }
            void type(const QString &, const QString &bytes) override {
                typed += bytes;
                if (bytes.startsWith("\x1b[200~")) ++used.inputs; // as TerminalHost counts the app's own pastes
            }
            QStringList screen(const QString &) const override { return {}; }
            void showAsked(const QString &, const QString &) override {}
        } terminals;
        Env env;
        env.daemon.seedPulls();
        QVERIFY(env.connected());
        env.controller.question()->setTerminals(&terminals);
        env.controller.question()->setEnterDelay(1);
        PullsController *pulls = env.controller.pulls();
        QTRY_VERIFY(pulls->supported());
        pulls->watch("s3");
        QTRY_COMPARE(pulls->card().value("checks").toList().size(), 3);
        pulls->toggleLog("c1");
        QTRY_VERIFY(pulls->card().value("checks").toList().first().toMap().value("log").toString().contains("unused variable"));
        // The owner's half-typed line would go along with the Return: nothing is sent, nothing is asked of Core.
        terminals.used.inputAt = QDateTime::currentDateTimeUtc();
        pulls->sendMarked();
        QCOMPARE(pulls->card().value("note").toString(), QString("There is a line in its terminal. Nothing was sent."));
        QTest::qWait(100);
        QCOMPARE(env.daemon.pullSends.size(), 0);
        // Typed while Core writes the message: nothing is typed.
        terminals.used = {};
        pulls->sendMarked();
        terminals.used.inputs = 1;
        QTRY_VERIFY(!pulls->card().value("busy").toBool());
        QCOMPARE(terminals.typed, QString());
        QCOMPARE(pulls->card().value("note").toString(), QString("There is a line in its terminal. Nothing was sent."));
        env.daemon.pullSends.clear();
        terminals.used = {};
        pulls->sendMarked(); // nothing marked: all of it
        pulls->sendMarked(); // a double click
        QTRY_VERIFY(terminals.typed.endsWith('\r'));
        QCOMPARE(env.daemon.pullSends.size(), 1);
        QCOMPARE(env.daemon.pullSends.first().value("all").toBool(), true);
        QCOMPARE(terminals.typed, pasteInput("Lint failed:\nunused variable") + "\r");
        QTRY_VERIFY(!pulls->card().value("busy").toBool());
        pulls->mark("t1", true);
        QCOMPARE(pulls->card().value("sendLabel").toString(), QString("Send 1 to agent"));
        pulls->sendMarked();
        QTRY_COMPARE(env.daemon.pullSends.size(), 2);
        QCOMPARE(env.daemon.pullSends.last().value("threads").toArray().at(0).toString(), QString("t1"));
        QVERIFY(env.daemon.pullSends.last().value("checks").toArray().isEmpty());
        // Without the terminal nothing is asked of Core: its message would have nowhere to go.
        QTRY_VERIFY(!pulls->card().value("busy").toBool());
        terminals.there = 0;
        pulls->sendOne("c1");
        QVERIFY(pulls->card().value("note").toString().contains("terminal"));
        QCOMPARE(env.daemon.pullSends.size(), 2);
        // A merge sends the commit shown; a lost answer says to look first.
        env.daemon.pullLosesAnswer = true;
        pulls->merge("s3", "squash", "a1b2c3d4");
        QTRY_VERIFY(pulls->card().value("problem").toString().contains("Look at the pull request"));
        QCOMPARE(env.daemon.pullCalls.last().value("head_sha").toString(), QString("a1b2c3d4"));
        QCOMPARE(env.daemon.pullCalls.last().value("method").toString(), QString("squash"));
        env.controller.question()->setTerminals(nullptr);
    }

    void aLateSearchAnswerNeverReplacesANewerOne()
    {
        Env env;
        env.daemon.seedSearch();
        env.daemon.searchDeferred = true;
        QVERIFY(env.connected());
        SearchController *search = env.controller.search();
        QTRY_VERIFY(search->supported());
        search->setPauseMs(20);
        search->setWords("nging");
        search->setWords("nginx");
        QTRY_COMPARE(env.daemon.searches.size(), 1); // only after the pause
        search->setWords("multipart");
        QTRY_COMPARE(env.daemon.searches.size(), 2);
        const QJsonObject newer = env.daemon.searchResults(env.daemon.searches.last());
        QVERIFY(env.server.release("search.query", FakeReply::ok(env.daemon.searchResults(env.daemon.searches.first()))));
        QTest::qWait(100);
        QVERIFY(!search->answered());
        QVERIFY(env.server.release("search.query", FakeReply::ok(newer)));
        QTRY_COMPARE(search->hits().size(), 3);
        QCOMPARE(search->notSearched(), QString("build-mini"));
        env.daemon.searchDeferred = false;
        search->setProject("shop-api");
        search->setAgent("claude");
        search->setDays(7);
        search->setInOutput(true);
        QTRY_COMPARE(search->hits().size(), 1);
        const QJsonObject asked = env.daemon.searches.last();
        QCOMPARE(asked.value("project").toString(), QString("shop-api"));
        QCOMPARE(asked.value("in_output").toBool(), true);
        QVERIFY(asked.contains("since"));
        search->setWords("  ");
        QTRY_VERIFY(!search->answered());
        QCOMPARE(env.daemon.searches.last(), asked); // no words, no search
    }

    void aLongConversationIsReadInPagesAtItsMatches()
    {
        Env env;
        env.daemon.seedSearch();
        auto &long_ = env.daemon.conversations[2];
        long_.messages.clear();
        for (int n = 0; n < 5000; ++n) long_.messages << QPair<QString, QString>{n % 2 ? "agent" : "owner", n == 700 || n == 4200 ? "the multipart <b> part\nsecond line" : "line"};
        QVERIFY(env.connected());
        SearchController *search = env.controller.search();
        QTRY_VERIFY(search->supported());
        search->setPauseMs(1);
        search->setWords("multipart");
        QTRY_VERIFY(search->answered());
        search->read("k3", 700);
        QTRY_COMPARE(search->messages()->rowCount(), 100);
        QCOMPARE(search->current(), 700);
        QCOMPARE(search->match(), 1);
        QCOMPARE(search->matchCount(), 2);
        const int row = search->messages()->rowOf(700);
        const QString html = search->messages()->index(row, 0).data(MessagesModel::HtmlRole).toString();
        QVERIFY2(html.contains("&lt;b&gt;") && html.contains("<br>") && html.contains("<b>multipart</b></span>"), qPrintable(html));
        const int first = search->messages()->firstNumber(), last = search->messages()->lastNumber();
        search->earlier();
        QTRY_VERIFY(search->messages()->firstNumber() < first);
        search->later();
        QTRY_VERIFY(search->messages()->lastNumber() > last);
        search->step(1);
        QTRY_VERIFY(search->messages()->rowOf(4200) >= 0);
        QCOMPARE(search->current(), 4200);
        QVERIFY(search->messages()->rowCount() <= 100); // the far page replaces what was there
        // Core refuses to continue one that an agent has: the reason, and the agent to open.
        env.controller.setSection("search");
        env.daemon.continueRefused = true;
        search->continueFrom("k3");
        QTRY_COMPARE(search->conversation().value("sessionId").toString(), QString("s3"));
        QCOMPARE(search->problem(), QString("An agent has this conversation."));
        env.daemon.continueRefused = false;
        search->continueFrom("k1", "/home/sam/IdeaProjects/infra");
        QTRY_VERIFY(!env.controller.selectedAgentId().isEmpty());
        QCOMPARE(env.daemon.continues.last().value("folder").toString(), QString("/home/sam/IdeaProjects/infra"));
    }

    void aNewIndexIsSearchedAgainOnceAndOnlyForAListThatIsShown()
    {
        Env env;
        env.daemon.seedSearch();
        env.daemon.indexing = true;
        QVERIFY(env.connected());
        SearchController *search = env.controller.search();
        QTRY_VERIFY(search->supported());
        search->setListShown(true);
        search->setPauseMs(1);
        search->setWords("multipart");
        QTRY_VERIFY(search->answered());
        auto index = [&](bool reading) {
            env.server.pushEvent({{"type", "search_index_changed"}, {"data", QJsonObject{{"indexing", reading}, {"conversations", 3}}}});
            QTest::qWait(60);
        };
        env.daemon.indexing = false;
        index(false); // the first fill ended
        QCOMPARE(env.daemon.searches.size(), 2);
        index(true); // a conversation grew
        index(false);
        QCOMPARE(env.daemon.searches.size(), 2);
        search->setListShown(false);
        env.daemon.indexing = true;
        search->rebuild();
        QTRY_VERIFY(search->indexing());
        env.daemon.indexing = false;
        index(false);
        QCOMPARE(env.daemon.searches.size(), 2); // nobody looks
        search->setListShown(true);
        QTRY_COMPARE(env.daemon.searches.size(), 3);
    }

    void theLastChosenMatchWinsAndMoreResultsAreNotMixedIntoNewWords()
    {
        Env env;
        env.daemon.seedSearch();
        env.daemon.moreHits = true;
        auto &long_ = env.daemon.conversations[2];
        long_.messages.clear();
        for (int n = 0; n < 5000; ++n) long_.messages << QPair<QString, QString>{"agent", n == 700 || n == 4200 ? "multipart" : "line"};
        QVERIFY(env.connected());
        SearchController *search = env.controller.search();
        QTRY_VERIFY(search->supported());
        search->setPauseMs(1);
        search->setWords("multipart");
        QTRY_VERIFY(search->answered());
        search->read("k3", 700);
        QTRY_COMPARE(search->messages()->rowCount(), 100);
        env.daemon.conversationDeferred = true;
        const QJsonObject far{{"key", "k3"}, {"matches", QJsonArray{700, 4200}}, {"messages", QJsonArray{QJsonObject{{"n", 4200}, {"kind", "agent"}}}}};
        // Next and at once Previous: what was asked for the next one does not take the owner there.
        search->step(1);
        search->step(-1);
        QTRY_COMPARE(env.daemon.conversationCalls.size(), 2);
        QVERIFY(env.server.release("search.conversation", FakeReply::ok(far)));
        QTest::qWait(100);
        QCOMPARE(search->current(), 700);
        QVERIFY(search->messages()->rowOf(700) >= 0);
        // A page that could not be read leaves the counter at what is on screen.
        search->step(1);
        QTRY_COMPARE(env.daemon.conversationCalls.size(), 3);
        QVERIFY(env.server.release("search.conversation", FakeReply::error(error_code::Internal, "disk")));
        QTRY_COMPARE(search->problem(), QString("disk"));
        QCOMPARE(search->match(), 1);
        // "Continue from here" made an agent: that one is offered from now on.
        env.controller.setSection("search");
        search->closeConversation();
        search->continueFrom("k3");
        QTRY_VERIFY(!env.controller.selectedAgentId().isEmpty());
        QTRY_COMPARE(search->hits().last().toMap().value("sessionId").toString(), env.controller.selectedAgentId());
        // "More results" while new words wait for the pause.
        search->setPauseMs(300);
        const int asked = int(env.daemon.searches.size());
        search->setWords("nginx");
        search->moreResults();
        QTest::qWait(100);
        QCOMPARE(env.daemon.searches.size(), asked);
    }

    void aPullRequestPanelsNotesGoWithTheirCauses()
    {
        Env env;
        env.daemon.seedPulls();
        env.daemon.pullGetFails = "GitHub is not connected.";
        QVERIFY(env.connected());
        PullsController *pulls = env.controller.pulls();
        QTRY_VERIFY(pulls->supported());
        pulls->setPollInterval(40);
        pulls->watch("s3");
        QTRY_COMPARE(pulls->card().value("note").toString(), QString("GitHub is not connected."));
        env.daemon.pullGetFails.clear();
        QTRY_COMPARE(pulls->card().value("note").toString(), QString());
        QVERIFY(pulls->needsOwner("s3")); // a check failed
        // "Answer that first" goes when the question is over.
        Session asking = env.daemon.sessions.value("s3");
        asking.state = SessionState::WaitingOnMe;
        asking.waitingReason = WaitingReason::Terminal;
        env.daemon.pushSession(asking);
        QTRY_COMPARE(env.controller.session("s3")->state, SessionState::WaitingOnMe);
        pulls->sendOne("c1");
        QVERIFY(pulls->card().value("note").toString().contains("Answer that first"));
        asking.state = SessionState::Running;
        asking.waitingReason.reset();
        env.daemon.pushSession(asking);
        QTRY_COMPARE(pulls->card().value("note").toString(), QString());
    }

    void thePullRequestMarkComesWithTheAgentAfterARestart()
    {
        Env env;
        env.daemon.seedPulls();
        QVERIFY(env.connected());
        PullsController *pulls = env.controller.pulls();
        QTRY_VERIFY(pulls->supported());
        QTRY_VERIFY(env.controller.session("s3"));
        QVERIFY(pulls->needsOwner("s3")); // nothing was asked of Core about it
        QCOMPARE(env.daemon.pullGets, 0);
        QVERIFY(!pulls->needsOwner("s1"));
        Session quiet = env.daemon.sessions.value("s3");
        quiet.pullNeedsYou = false;
        env.daemon.pushSession(quiet);
        QTRY_VERIFY(!pulls->needsOwner("s3"));
    }

    void anAnswerAskedBeforeThePullRequestWasChangedIsDropped()
    {
        Env env;
        env.daemon.seedPulls();
        QVERIFY(env.connected());
        PullsController *pulls = env.controller.pulls();
        QTRY_VERIFY(pulls->supported());
        const QJsonObject old = env.daemon.pullView("s3");
        env.daemon.pullGetDeferred = true;
        pulls->setPollInterval(30000);
        pulls->watch("s3");
        QTRY_COMPARE(env.daemon.pullGets, 1);
        pulls->setUrl("s3", "https://github.com/example/shop-api/pull/77");
        QTRY_VERIFY(pulls->card().value("url").toString().endsWith("/77"));
        QVERIFY(env.server.release("pulls.get", FakeReply::ok(old)));
        QTest::qWait(100);
        QVERIFY(pulls->card().value("url").toString().endsWith("/77"));
        pulls->refresh();
        QTRY_COMPARE(env.daemon.pullGets, 2);
        const QJsonObject followed = env.daemon.pullView("s3");
        pulls->setUrl("s3", "");
        QTRY_VERIFY(!pulls->has("s3"));
        QVERIFY(env.server.release("pulls.get", FakeReply::ok(followed)));
        QTest::qWait(100);
        QVERIFY(!pulls->has("s3"));
        // Nor does an event of another pull request than the agent's present one.
        pulls->setUrl("s3", "https://github.com/example/shop-api/pull/88");
        QTRY_VERIFY(pulls->card().value("url").toString().endsWith("/88"));
        QTRY_VERIFY(env.controller.session("s3")->prUrl.endsWith("/88"));
        QJsonObject late = old;
        QJsonObject other = late.value("pull").toObject();
        other.insert("fetched_at", "2026-12-23T23:00:00Z");
        late.insert("pull", other);
        env.server.pushEvent({{"type", "pull_request_changed"}, {"data", late}});
        QTest::qWait(100);
        QVERIFY(pulls->card().value("url").toString().endsWith("/88"));
        pulls->setUrl("s3", "");
        QTRY_VERIFY(!pulls->has("s3"));
        // Nor does an event of what is not followed any more.
        pulls->take(old);
        QVERIFY(!pulls->has("s3"));
    }

    void aLateAnswerDoesNotTakeTheOwnerElsewhere()
    {
        Env env;
        env.daemon.seedPulls();
        env.daemon.seedSearch();
        QVERIFY(env.connected());
        PullsController *pulls = env.controller.pulls();
        QTRY_VERIFY(pulls->supported());
        QTRY_VERIFY(env.controller.session("s3"));
        QSignalSpy notices(&env.controller, &AppController::notify);
        const QString url = "https://github.com/example/shop-api/pull/77";
        env.controller.openAgent("s1", "terminal");
        pulls->setUrl("s3", url);
        QTRY_COMPARE(notices.count(), 1);
        QCOMPARE(env.controller.selectedAgentId(), QString("s1"));
        QCOMPARE(notices.last().at(3).toString(), QString("s3"));
        env.controller.openAgent("s3", "info");
        pulls->setUrl("s3", url);
        QTRY_COMPARE(env.controller.panel(), QString("pull"));
        QCOMPARE(notices.count(), 1);
        // "Continue from here", answered after the owner left the search page.
        env.controller.selectAgent({});
        env.controller.setSection("inbox");
        env.controller.search()->continueFrom("k3");
        QTRY_COMPARE(notices.count(), 2);
        QCOMPARE(env.controller.selectedAgentId(), QString());
        QVERIFY(!notices.last().at(3).toString().isEmpty());
    }

    void aCoreWithoutTheCapabilitiesOffersNeitherPullRequestsNorSearch()
    {
        Env env(true);
        env.daemon.seedPulls();
        QVERIFY(env.connected());
        QTest::qWait(100);
        QVERIFY(!env.controller.pulls()->supported());
        QVERIFY(!env.controller.pulls()->has("s3"));
        QVERIFY(!env.controller.search()->supported());
    }

    void severalTicketsStartTogetherAndOneThatFailsStaysWithItsReason()
    {
        Env env;
        env.daemon.seedTemplates();
        env.daemon.seedInboxSamples();
        env.daemon.suggestDeferred = true;
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.templates()->supported());
        StartPlan *plan = env.controller.startPlan();
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 3);
        QTRY_COMPARE(env.controller.repos().size(), 1);
        // i1 has an agent already: shown, and left out.
        plan->begin({"i1", "i2", "i3", "i4"});
        auto field = [&](const char *id, const char *name) {
            for (const auto &l : plan->lines())
                if (l.toMap().value("id") == id) return l.toMap().value(name);
            return QVariant();
        };
        QCOMPARE(plan->lines().size(), 4);
        QCOMPARE(field("i1", "included").toBool(), false);
        QCOMPARE(field("i1", "agentName").toString(), QString("DO-4631 DocDB migration"));
        // Two suggestions at a time.
        QTRY_COMPARE(env.daemon.suggestAsked.size(), 2);
        plan->setRepo("i2", "/home/sam/IdeaProjects/infra");
        QVERIFY(env.server.release("workspace.suggest", FakeReply::ok(QJsonObject{{"primary", QJsonObject{{"path", "/elsewhere"}, {"name", "x"}}},
                                                                                    {"confidence", "high"}, {"method", "link"}})));
        QTest::qWait(100);
        QCOMPARE(field("i2", "repo").toString(), QString("/home/sam/IdeaProjects/infra")); // chosen by hand stays
        QCOMPARE(field("i3", "branch").toString(), QString("find-why-the-jenkins-agent-image-is-flak")); // no Slack id
        plan->setRepo("i3", "/home/sam/IdeaProjects/infra");
        plan->setRepo("i4", "/home/sam/IdeaProjects/infra");
        QVERIFY(plan->canStart());
        QCOMPARE(plan->startCount(), 3);
        env.daemon.createFailures = {"i3"};
        const QString shownBefore = env.controller.selectedAgentId();
        plan->start();
        plan->start(); // a double click
        QTRY_COMPARE(env.daemon.creates.size(), 3);
        QTRY_COMPARE(field("i3", "status").toString(), QString("failed"));
        QCOMPARE(field("i3", "error").toString(), QString("the branch is checked out somewhere else"));
        QTRY_COMPARE(field("i2", "status").toString(), QString("started"));
        QCOMPARE(env.controller.selectedAgentId(), shownBefore); // the owner stays on the sheet
        QVERIFY(!plan->done());
        env.daemon.createFailures.clear();
        plan->retry("i3");
        QTRY_COMPARE(field("i3", "status").toString(), QString("started"));
        QCOMPARE(env.daemon.creates.size(), 4);
        QVERIFY(plan->done());

        // One template for all, with its blank typed once and each ticket's own words.
        plan->begin({"i2", "i4"});
        QCOMPARE(field("i2", "included").toBool(), false); // has an agent now
        plan->setIncluded("i2", true);
        plan->setIncluded("i4", true);
        plan->useTemplate("t1");
        QCOMPARE(plan->blanks(), QStringList{"area"});
        QVERIFY(!plan->canStart());
        plan->setValue("area", "modules");
        QVERIFY(plan->canStart());
        env.daemon.creates.clear();
        plan->start();
        QTRY_COMPARE(env.daemon.creates.size(), 2);
        QVERIFY(env.daemon.creates[0].value("first_prompt").toString().startsWith("Fix infra#812: Review: add EKS node group autoscaling"));
        QCOMPARE(env.daemon.creates[0].value("workspace").toObject().value("branch").toString(), QString("fix/infra-812-review-add-eks-node-group-autoscaling"));
    }

    void noInternalSlackIdIsShownForAnItemOrItsAgent()
    {
        Env env;
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.session("s3").has_value());
        env.controller.callRpc("sessions.link_source", {{"id", "s3"}, {"source_item_id", "i3"}}, [](const RpcResult &) {});
        QTRY_COMPARE(env.controller.session("s3")->sourceItemId, QString("i3"));
        QString shown;
        for (const auto &e : env.controller.jump("jenkins", {}))
            shown += e.toMap().value("title").toString() + ' ' + e.toMap().value("note").toString() + '\n';
        // The list carries no channel (docs/api.md), so the source says what it is.
        QVERIFY2(shown.contains("Slack"), qPrintable(shown));
        QVERIFY2(!shown.contains("C01/1712"), qPrintable(shown));
    }

    void theJumpFieldsYesGoesOnlyToTheQuestionItShowed()
    {
        Env env;
        QVERIFY(env.connected());
        Question q;
        q.id = "p1"; q.kind = "permission"; q.title = "Wants to run a command"; q.detail = "ls"; q.yesNo = true; q.brief = true;
        env.daemon.ask("s3", q);
        QTRY_VERIFY(env.controller.session("s3")->question);
        auto yes = [&] {
            for (const auto &e : env.controller.jump("answer jenkins", {}))
                if (e.toMap().value("kind") == "yes") return e.toMap();
            return QVariantMap();
        };
        QTRY_VERIFY(!env.controller.question()->ask("s3")->key.isEmpty());
        env.controller.question()->probe();
        const QVariantMap shown = yes();
        // No terminal here, but Claude takes a yes through its hook.
        QCOMPARE(shown.value("detail").toString(), QString("ls"));
        q.id = "p2"; q.detail = "rm -r build"; q.brief = true;
        env.daemon.ask("s3", q);
        QTRY_COMPARE(env.controller.session("s3")->question->id, QString("p2"));
        env.controller.answerYes(shown.value("id").toString());
        QTest::qWait(200);
        QVERIFY(env.daemon.answers.isEmpty());
        env.controller.answerYes(yes().value("id").toString());
        QTRY_COMPARE(env.daemon.answers.size(), 1);
    }

    void aPermissionThatIsNotBriefHasNoYesInTheJumpField()
    {
        Env env;
        QVERIFY(env.connected());
        Question q;
        q.id = "p1"; q.kind = "permission"; q.title = "Wants to run a command"; q.yesNo = true;
        q.detail = QString(300, QChar('x'));
        env.daemon.ask("s3", q);
        QTRY_VERIFY(env.controller.session("s3")->question);
        QTRY_VERIFY(!env.controller.question()->ask("s3")->key.isEmpty());
        env.controller.question()->probe();
        auto hasYes = [&] {
            for (const auto &e : env.controller.jump("answer jenkins", {}))
                if (e.toMap().value("kind") == "yes") return true;
            return false;
        };
        QVERIFY(!hasYes());
        q.detail = "ls\nrm x";
        env.daemon.ask("s3", q);
        QTRY_COMPARE(env.controller.session("s3")->question->detail, QString("ls\nrm x"));
        QVERIFY(!hasYes());
    }

    void aBriefPermissionKeepsItsYesAndItsWholeCommand()
    {
        Env env;
        QVERIFY(env.connected());
        Question q;
        q.id = "p1"; q.kind = "permission"; q.title = "Wants to run a command"; q.yesNo = true; q.brief = true;
        q.detail = "cargo test --workspace --all-targets -- --test-threads=1 --nocapture x";
        env.daemon.ask("s3", q);
        QTRY_VERIFY(env.controller.session("s3")->question);
        QTRY_VERIFY(!env.controller.question()->ask("s3")->key.isEmpty());
        env.controller.question()->probe();
        QVariantMap yes;
        for (const auto &e : env.controller.jump("answer jenkins", {}))
            if (e.toMap().value("kind") == "yes") yes = e.toMap();
        QCOMPARE(yes.value("detail").toString(), q.detail);
    }

    void theJumpFieldsYesIsNotSentOnceTheQuestionIsNoLongerBrief()
    {
        Env env;
        QVERIFY(env.connected());
        Question q;
        q.id = "p1"; q.kind = "permission"; q.title = "Wants to run a command"; q.detail = "ls"; q.yesNo = true; q.brief = true;
        env.daemon.ask("s3", q);
        QTRY_VERIFY(env.controller.session("s3")->question);
        QTRY_VERIFY(!env.controller.question()->ask("s3")->key.isEmpty());
        env.controller.question()->probe();
        QString entry;
        for (const auto &e : env.controller.jump("answer jenkins", {}))
            if (e.toMap().value("kind") == "yes") entry = e.toMap().value("id").toString();
        QVERIFY(!entry.isEmpty());
        q.brief = false; q.detail = "ls -la /etc/with/a/much/longer/path/that/is/no/longer/brief";
        env.daemon.ask("s3", q);
        QTRY_COMPARE(env.controller.session("s3")->question->detail, q.detail);
        env.controller.answerYes(entry);
        QTest::qWait(200);
        QVERIFY(env.daemon.answers.isEmpty());
    }

    void anIncompletePermissionHasNoYesInTheJumpFieldOrAnywhere()
    {
        Env env;
        QVERIFY(env.connected());
        Question q;
        q.id = "p1"; q.kind = "permission"; q.title = "Wants to run a command; only its parts are known"; q.detail = "ls";
        q.yesNo = true; q.incomplete = true;
        env.daemon.ask("s3", q);
        QTRY_VERIFY(env.controller.session("s3")->question);
        QTRY_VERIFY(!env.controller.question()->ask("s3")->key.isEmpty());
        env.controller.question()->probe();
        QTRY_VERIFY(!env.controller.question()->controlsOf("s3").value("buttons").toList().isEmpty());
        for (const auto &e : env.controller.jump("answer jenkins", {}))
            QVERIFY(e.toMap().value("kind") != "yes");
        env.controller.answerYes("s3/p1");
        QTest::qWait(200);
        QVERIFY(env.daemon.answers.isEmpty());
    }

    // ---- faults the review of the Mac's 0.1.10 found, looked for here ----

    static QVariant lineField(StartPlan *plan, const QString &id, const char *name)
    {
        for (const auto &l : plan->lines())
            if (l.toMap().value("id") == id) return l.toMap().value(name);
        return {};
    }

    void aTypedBlankFillsOnlyTheTicketsWithNoValueOfTheirOwn()
    {
        Env env;
        env.daemon.seedTemplates();
        env.daemon.seedInboxSamples();
        env.daemon.templates[0].insert("first_prompt", "Do {ticket}.");
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.templates()->supported());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 3);
        QTRY_COMPARE(env.controller.repos().size(), 1);
        StartPlan *plan = env.controller.startPlan();
        plan->begin({"i2", "i3"}); // a pull request with a number, a Slack message without one
        plan->useTemplate("t1");
        QCOMPARE(plan->blanks(), QStringList{"ticket"});
        plan->setValue("ticket", "the typed one");
        plan->setRepo("i2", "/home/sam/IdeaProjects/infra");
        plan->setRepo("i3", "/home/sam/IdeaProjects/infra");
        plan->start();
        QTRY_COMPARE(env.daemon.creates.size(), 2);
        const QString own = env.controller.inboxItem("i2").value("externalId").toString();
        for (const QJsonObject &sent : std::as_const(env.daemon.creates))
            QCOMPARE(sent.value("first_prompt").toString(),
                     sent.value("source_item_id") == "i2" ? "Do " + own + "." : QString("Do the typed one."));
    }

    void aFolderTemplateWithoutAFolderAsksForOne()
    {
        Env env;
        env.daemon.seedTemplates();
        env.daemon.seedInboxSamples();
        env.daemon.templates[0] = QJsonObject{{"id", "t1"}, {"name", "In a folder"}, {"color", "grey"}, {"workspace", "folder"}, {"first_prompt", "Look."}};
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.templates()->supported());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 3);
        QTRY_COMPARE(env.controller.repos().size(), 1);
        StartPlan *plan = env.controller.startPlan();
        plan->begin({"i2", "i4"});
        plan->useTemplate("t1");
        QVERIFY(plan->needsFolder());
        QVERIFY(!plan->canStart()); // the one saved repository is not taken for it
        plan->setFolder("/home/sam/notes");
        QVERIFY(plan->canStart());
        plan->start();
        QTRY_COMPARE(env.daemon.creates.size(), 2);
        QCOMPARE(env.daemon.creates[0].value("workspace").toObject().value("path").toString(), QString("/home/sam/notes"));
    }

    // 0.1.31: a Slack message may have nothing to do with a repository.
    void severalItemsStartInTheChosenPlaceAndOnlyThatPlaceCanBlock()
    {
        Env env;
        env.daemon.seedInboxSamples();
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 3);
        QTRY_COMPARE(env.controller.repos().size(), 1);
        StartPlan *plan = env.controller.startPlan();
        plan->begin({"i2", "i3"});
        QCOMPARE(plan->workspace(), QString("worktree")); // where it starts
        plan->setRepo("i2", "");
        plan->setRepo("i3", "");
        QVERIFY(!plan->canStart()); // no repository
        plan->setWorkspace("scratch");
        QVERIFY(plan->canStart());
        plan->setWorkspace("folder");
        QVERIFY(plan->needsFolder());
        QVERIFY(!plan->needsRepo());
        QVERIFY(!plan->canStart()); // no folder
        plan->setFolder("/home/sam/notes");
        QVERIFY(plan->canStart());
        plan->setWorkspace("worktree"); // what was typed for the folder is kept, and not sent
        QVERIFY(!plan->canStart());
        plan->setRepo("i2", "/home/sam/IdeaProjects/infra");
        plan->setRepo("i3", "/home/sam/IdeaProjects/infra");
        plan->setWorkspace("folder");
        QCOMPARE(lineField(plan, "i2", "folder").toString(), QString("/home/sam/notes"));
        plan->start();
        QTRY_COMPARE(env.daemon.creates.size(), 2);
        for (const QJsonObject &sent : std::as_const(env.daemon.creates)) { // one folder for both, each with its item as the brief
            QCOMPARE(sent.value("workspace").toObject().value("kind").toString(), QString("folder"));
            QCOMPARE(sent.value("workspace").toObject().value("path").toString(), QString("/home/sam/notes"));
            QVERIFY(!sent.value("workspace").toObject().contains("repo_path"));
            QVERIFY(!sent.value("source_item_id").toString().isEmpty());
        }
    }

    void aScratchFolderIsStartedForAnItemWithoutAnyRepository()
    {
        Env env;
        env.daemon.seedInboxSamples();
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 3);
        StartPlan *plan = env.controller.startPlan();
        plan->begin({"i3"});
        plan->setWorkspace("scratch");
        plan->start();
        QTRY_COMPARE(env.daemon.creates.size(), 1);
        QCOMPARE(env.daemon.creates[0].value("workspace").toObject().value("kind").toString(), QString("scratch"));
        QCOMPARE(env.daemon.creates[0].value("source_item_id").toString(), QString("i3"));
    }

    void aTemplateSetsThePlaceAndTheOwnerChangesItAfterwards()
    {
        Env env;
        env.daemon.seedTemplates();
        env.daemon.seedInboxSamples();
        env.daemon.templates[0] = QJsonObject{{"id", "t1"}, {"name", "Scratch"}, {"color", "grey"}, {"workspace", "scratch"}, {"first_prompt", "Look."}};
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.templates()->supported());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 3);
        StartPlan *plan = env.controller.startPlan();
        plan->begin({"i3"});
        plan->useTemplate("t1");
        QCOMPARE(plan->workspace(), QString("scratch"));
        plan->setWorkspace("folder");
        QVERIFY(plan->needsFolder()); // the template names none of its own for a folder it did not ask for
        plan->setFolder("/home/sam/notes");
        plan->start();
        QTRY_COMPARE(env.daemon.creates.size(), 1);
        QCOMPARE(env.daemon.creates[0].value("workspace").toObject().value("path").toString(), QString("/home/sam/notes"));
        QCOMPARE(env.daemon.creates[0].value("first_prompt").toString(), QString("Look.")); // the rest of the template stays
    }

    void aFolderTemplateIsNoRepositoryAndRepositoriesChosenBeforeStay()
    {
        Env env;
        env.daemon.seedTemplates();
        env.daemon.seedInboxSamples();
        env.daemon.templates[0] = QJsonObject{{"id", "t1"}, {"name", "In a folder"}, {"color", "grey"}, {"workspace", "folder"}, {"repo_path", "/home/sam/notes"}};
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.templates()->supported());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 3);
        QTRY_COMPARE(env.controller.repos().size(), 1);
        StartPlan *plan = env.controller.startPlan();
        plan->begin({"i2", "i3"});
        plan->setRepo("i2", "/home/sam/chosen2");
        plan->setRepo("i3", "/home/sam/chosen3");
        plan->useTemplate("t1");
        QCOMPARE(plan->workspace(), QString("folder"));
        QCOMPARE(lineField(plan, "i2", "folder").toString(), QString("/home/sam/notes"));
        plan->setWorkspace("worktree");
        QCOMPARE(lineField(plan, "i2", "repo").toString(), QString("/home/sam/chosen2")); // chosen before, and not the template's folder
        QCOMPARE(lineField(plan, "i3", "repo").toString(), QString("/home/sam/chosen3"));
        QVERIFY(plan->canStart());
    }

    void comingBackToTheRepositoryAsksCoreOnlyForLinesWithoutAnAnswer()
    {
        Env env;
        env.daemon.seedInboxSamples();
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 3);
        QTRY_COMPARE(env.controller.repos().size(), 1);
        env.daemon.suggestDeferred = true;
        StartPlan *plan = env.controller.startPlan();
        plan->begin({"i2", "i3"});
        QTRY_COMPARE(env.daemon.suggestAsked.size(), 2);
        plan->setWorkspace("scratch"); // while Core is asked
        plan->setWorkspace("worktree");
        QVERIFY(env.server.release("workspace.suggest", FakeReply::ok(QJsonObject{{"primary", QJsonObject{{"path", "/elsewhere"}, {"name", "x"}}},
                                                                                    {"confidence", "high"}, {"method", "link"}})));
        QTest::qWait(200);
        QCOMPARE(lineField(plan, "i2", "repo").toString(), QString("/elsewhere")); // the answer was not lost
        plan->setWorkspace("folder");
        plan->setWorkspace("worktree");
        QTest::qWait(200);
        QCOMPARE(env.daemon.suggestAsked.size(), 2); // and nobody was asked again
    }

    void aScratchAgentDoesNotTakeTheDefaultAgentOfARepositoryItDoesNotUse()
    {
        Env env;
        env.daemon.seedInboxSamples();
        env.daemon.repos.begin().value().defaultAgent = AgentKind::Codex;
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 3);
        QTRY_COMPARE(env.controller.repos().size(), 1);
        StartPlan *plan = env.controller.startPlan();
        plan->begin({"i3"});
        plan->setRepo("i3", env.controller.repos().first().toMap().value("path").toString());
        QCOMPARE(lineField(plan, "i3", "agent").toString(), QString("codex"));
        plan->setWorkspace("scratch");
        QCOMPARE(lineField(plan, "i3", "agent").toString(), QString("claude")); // the setting's
    }

    void tryingAgainAfterAnUnclearStartTakesTheAgentThatAppeared()
    {
        Env env;
        env.daemon.seedInboxSamples();
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 3);
        QTRY_COMPARE(env.controller.repos().size(), 1);
        StartPlan *plan = env.controller.startPlan();
        plan->begin({"i2", "i4"});
        env.daemon.createSilent = true;
        plan->start();
        QTRY_COMPARE(env.daemon.creates.size(), 2);
        env.server.dropClients();
        QTRY_COMPARE(lineField(plan, "i2", "status").toString(), QString("failed"));
        QVERIFY(lineField(plan, "i2", "error").toString().contains("Not sure"));
        env.daemon.createSilent = false;
        QVERIFY(env.connected());
        QTRY_COMPARE(env.controller.agentCount(), env.daemon.sessions.size());
        plan->retry("i2");
        plan->start(); // and the rest
        QTRY_VERIFY(plan->done());
        QCOMPARE(env.daemon.creates.size(), 2);
    }

    void aStartedAgentShowsOnItsItemAtOnce()
    {
        Env env;
        env.daemon.seedInboxSamples();
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 3);
        QTRY_COMPARE(env.controller.repos().size(), 1);
        // The list comes later than the answer.
        env.server.setHandler("inbox.list", [](const QJsonObject &) { return FakeReply::defer(); });
        StartPlan *plan = env.controller.startPlan();
        plan->begin({"i2"});
        QSignalSpy started(plan, &StartPlan::started);
        plan->start();
        QTRY_COMPARE(started.size(), 1);
        QVERIFY(!env.controller.inboxItem("i2").value("sessionId").toString().isEmpty());
    }

    void savingTwiceMakesOneTemplateAndEveryDeleteCanBeUndone()
    {
        Env env;
        env.daemon.seedTemplates();
        QVERIFY(env.connected());
        TemplatesController *t = env.controller.templates();
        QTRY_VERIFY(t->supported() && t->list().size() == 2);
        const QString added = t->add({{"name", "Once"}});
        t->save(added);
        t->save(added);
        QTRY_COMPARE(t->list().size(), 3);
        QTest::qWait(100);
        QCOMPARE(env.daemon.templates.size(), 3);
        t->remove("t1");
        QTRY_COMPARE(t->list().size(), 2);
        t->remove("t2");
        QTRY_COMPARE(t->list().size(), 1);
        t->undoDelete();
        QTRY_COMPARE(t->list().size(), 2);
        QCOMPARE(t->deletedName(), QString("Fix a ticket"));
        t->undoDelete();
        QTRY_COMPARE(t->list().size(), 3);
        QCOMPARE(t->deletedName(), QString());
    }

    void aTemplateChangedInAnotherAppKeepsOnlyWhatWasEditedHere()
    {
        Env env;
        env.daemon.seedTemplates();
        QVERIFY(env.connected());
        TemplatesController *t = env.controller.templates();
        QTRY_VERIFY(t->supported() && t->list().size() == 2);
        t->edit("t1", "name", "My name");
        t->edit("t2", "name", "Mine too");
        env.daemon.templates[0].insert("first_prompt", "Written elsewhere.");
        const QJsonObject gone = env.daemon.templates.takeAt(1);
        t->reload();
        QTRY_COMPARE(t->get("t1").value("first_prompt").toString(), QString("Written elsewhere."));
        QCOMPARE(t->get("t1").value("name").toString(), QString("My name"));
        // Deleted elsewhere: said, and what was written is still there to be saved.
        QVERIFY(t->report().contains("deleted elsewhere"));
        QCOMPARE(t->rows().size(), 2);
        QVERIFY(t->isUnsaved("t2"));
        t->save("t1");
        QTRY_COMPARE(env.daemon.templates[0].value("name").toString(), QString("My name"));
        QCOMPARE(env.daemon.templates[0].value("first_prompt").toString(), QString("Written elsewhere."));
        Q_UNUSED(gone)
    }

    void unsavedTemplatesAndTypedCommentsAreAskedAboutBeforeLeaving()
    {
        Env env;
        env.daemon.seedTemplates();
        QVERIFY(env.connected());
        TemplatesController *t = env.controller.templates();
        QTRY_VERIFY(t->supported() && t->list().size() == 2);
        int left = 0;
        QSignalSpy asked(&env.controller, &AppController::leaveAsked);
        env.controller.requestLeave([&] { ++left; });
        QCOMPARE(left, 1);
        t->edit("t1", "name", "Half");
        env.controller.requestLeave([&] { ++left; });
        QCOMPARE(left, 1);
        QCOMPARE(asked.size(), 1);
        QVERIFY(env.controller.unsavedWork().contains("template"));
        env.controller.cancelLeave();
        t->revert("t1");
        env.controller.itemActions()->setDraft("i1", "half a sen");
        env.controller.requestLeave([&] { ++left; });
        QCOMPARE(left, 1);
        QVERIFY(env.controller.unsavedWork().contains("comment"));
    }

    void aDraftAndASendDoNotRunTogetherAndEachFailureSaysWhatFailed()
    {
        Env env;
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 0);
        InboxReader *reader = env.controller.reader();
        reader->open("i1");
        QTRY_VERIFY(!reader->loading());
        ItemActions *actions = env.controller.itemActions();
        actions->setDraft("i1", "Found it.");
        env.server.setHandler("inbox.draft_comment", [](const QJsonObject &) { return FakeReply::defer(); });
        actions->draftComment("i1");
        actions->act("i1", "comment");
        QTest::qWait(100);
        QVERIFY(env.daemon.acts.isEmpty());
        QVERIFY(env.server.release("inbox.draft_comment", FakeReply::error(-32012, "Claude did not answer.")));
        QTRY_COMPARE(actions->error("i1"), QString("No draft was written. Claude did not answer."));
        env.daemon.actDeferred = true;
        actions->act("i1", "comment");
        env.server.clearLog();
        actions->draftComment("i1");
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("inbox.draft_comment"), 0);
        env.daemon.peopleFailure = "Jira cannot be reached.";
        actions->searchPeople("i1", "da");
        QTRY_COMPARE(actions->peopleError(), QString("Could not search. Jira cannot be reached."));
        env.daemon.peopleFailure.clear();
        actions->searchPeople("i1", "dan");
        QCOMPARE(actions->peopleError(), QString());
    }

    void anItemThatCouldNotBeReadAfterAChangeIsReadAgain()
    {
        Env env;
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 0);
        InboxReader *reader = env.controller.reader();
        reader->open("i1");
        QTRY_VERIFY(!reader->loading());
        env.daemon.actDetailError = "Jira did not answer in time.";
        env.controller.itemActions()->setDraft("i1", "Found it.");
        env.server.clearLog();
        env.controller.itemActions()->act("i1", "comment");
        QTRY_COMPARE(env.daemon.acts.size(), 1);
        QTRY_COMPARE_WITH_TIMEOUT(env.server.countOf("inbox.open"), 1, 8000);
    }

    void templateTextImportAndBranchNames()
    {
        // A brace that never closes before a long word must not be tried from every place in it.
        QElapsedTimer clock;
        clock.start();
        QCOMPARE(blanksIn("{" + QString(200000, 'a') + " {b}"), QStringList{"b"});
        QVERIFY2(clock.elapsed() < 1000, qPrintable(QString::number(clock.elapsed())));
        QCOMPARE(blanksIn("{ } {  a  }"), QStringList{"  a  "});

        QCOMPARE(branchFrom("fix/{title}", {{"title", "Wait... done.lock"}}), QString("fix/wait.-done"));
        QCOMPARE(branchFrom("a..b/.x.lock/{title}", {{"title", "y"}}), QString("a.b/x/y"));

        Env env;
        env.daemon.seedTemplates();
        QVERIFY(env.connected());
        TemplatesController *t = env.controller.templates();
        QTRY_VERIFY(t->supported() && t->list().size() == 2);
        auto import = [&](const QByteArray &content) {
            const QString path = env.dir.filePath("in.json");
            QFile file(path);
            if (!file.open(QIODevice::WriteOnly)) return QString();
            file.write(content);
            file.close();
            t->dismissReport();
            t->importFile(QUrl::fromLocalFile(path));
            QTest::qWaitFor([&] { return !t->report().isEmpty(); }, 3000);
            return t->report();
        };
        QCOMPARE(import("[]"), QString("This file has no templates."));
        QVERIFY(import("{not json").startsWith("The file was not read"));
        QVERIFY(import(R"([{"name":"Imported","color":"grey","workspace":"scratch","first_prompt":""},{"color":"red"}])")
                    .contains("1 entry has no name"));
        t->dismissReport();
        t->importFile(QUrl::fromLocalFile(env.dir.filePath("nothing.json")));
        QVERIFY(t->report().startsWith("The file was not read"));
    }

    void aStartUsesTheSavedTemplate()
    {
        Env env;
        env.daemon.seedTemplates();
        env.daemon.seedInboxSamples();
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.templates()->supported());
        QTRY_VERIFY(env.controller.inbox()->rowCount() > 3);
        env.controller.templates()->edit("t1", "first_prompt", "Half written");
        StartPlan *plan = env.controller.startPlan();
        plan->begin({"i2"});
        plan->useTemplate("t1");
        QCOMPARE(plan->blanks(), QStringList{"area"});
    }

    void severalLargeTicketsAreWorkedOutOncePerChangeAndNotAfterTheSheetCloses()
    {
        Env env;
        env.daemon.seedTemplates();
        QStringList ids;
        for (int i = 0; i < 30; ++i) {
            SourceItem item;
            item.id = QStringLiteral("big%1").arg(i);
            item.source = SourceKind::Jira;
            item.externalId = QStringLiteral("DO-%1").arg(i);
            item.title = "Large";
            item.body = QString("line <with> & marks\n").repeated(10000);
            item.updatedAt = QDateTime::currentDateTimeUtc();
            env.daemon.inbox.insert(item.id, item);
            ids << item.id;
        }
        QVERIFY(env.connected());
        QTRY_VERIFY(env.controller.templates()->supported());
        QTRY_VERIFY(env.controller.inbox()->rowCount() >= 30);
        StartPlan *plan = env.controller.startPlan();
        plan->begin(ids);
        plan->useTemplate("t1");
        QElapsedTimer clock;
        clock.start();
        plan->setValue("area", "modules");
        for (int i = 0; i < 40; ++i) { plan->lines(); plan->canStart(); plan->blanks(); }
        QVERIFY2(clock.elapsed() < 1500, qPrintable(QString::number(clock.elapsed())));
        plan->end();
        QVERIFY(plan->lines().isEmpty());
        QSignalSpy changed(plan, &StartPlan::changed);
        Q_EMIT env.controller.countsChanged();
        QCOMPARE(changed.size(), 0);
    }

    // A list asked before a change made here and answered after it is the old one.
    void aTemplateListAskedBeforeAChangeHereIsAskedAgain()
    {
        Env env;
        env.daemon.seedTemplates();
        QVERIFY(env.connected());
        TemplatesController *t = env.controller.templates();
        QTRY_VERIFY(t->supported() && t->list().size() == 2);
        // Core tells of a change only later than it answers it.
        env.server.setHandler("templates.delete", [&](const QJsonObject &p) {
            env.daemon.templates.removeIf([&](const QJsonObject &o) { return o.value("id") == p.value("id"); });
            return FakeReply::ok();
        });
        env.server.setHandler("templates.save", [&](const QJsonObject &p) {
            QJsonObject saved = p.value("template").toObject();
            saved.insert("id", "t9");
            env.daemon.templates << saved;
            return FakeReply::ok(saved);
        });
        QJsonArray old;
        bool hold = true;
        env.server.setHandler("templates.list", [&](const QJsonObject &) {
            QJsonArray now;
            for (const auto &one : std::as_const(env.daemon.templates)) now << one;
            if (!std::exchange(hold, false)) return FakeReply::ok(now);
            old = now;
            return FakeReply::defer();
        });
        auto answerTheOldOne = [&] {
            QVERIFY(env.server.release("templates.list", FakeReply::ok(old)));
            QTest::qWait(200);
        };

        t->reload();
        t->remove("t1");
        QTRY_COMPARE(t->list().size(), 1);
        answerTheOldOne();
        QCOMPARE(t->list().size(), 1); // the deleted one does not come back

        hold = true;
        t->reload();
        const QString added = t->add({{"name", "New one"}});
        t->save(added);
        QTRY_COMPARE(t->list().size(), 2);
        t->edit("t9", "name", "New one, renamed");
        answerTheOldOne();
        QCOMPARE(t->report(), QString()); // not taken for deleted elsewhere
        QCOMPARE(t->rows().size(), 2);
        QCOMPARE(t->get("t9").value("name").toString(), QString("New one, renamed"));
    }

};

QTEST_MAIN(TstController)
#include "tst_controller.moc"
