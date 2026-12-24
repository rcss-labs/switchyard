// The plan screen (spec 0.1.15): every step and where it stands.
#include <QSignalSpy>

#include "coreenv.h"
#include "models/plan.h"
#include "stubterminals.h"

using namespace sy;

class TstPlan : public QObject {
    Q_OBJECT
    struct Env {
        CoreEnv env;
        PlanController *plan;
        explicit Env(const QString &fixture = "plan", bool show = true)
            : env([&fixture](FakeDaemon &d) { d.seedPlan(fixture); }), plan(env.controller.plan())
        {
            QVERIFY(env.connected());
            plan->setClock([] { return QDateTime::fromString("2026-12-24T09:54:00Z", Qt::ISODate); });
            if (!show) return;
            env.controller.selectAgent("");
            env.controller.setSection("plan");
            QTRY_VERIFY(plan->looked());
        }
        QVariantMap row(const QString &key) const { return plan->rows()->at(plan->rows()->rowOf(key)); }
        /// The readings that make Core look: what the screen asks, not the mark.
        int looks() const
        {
            int n = 0;
            for (const auto &r : env.server.requests()) n += r.first == "plan.get" && r.second.value("look") != QJsonValue(false);
            return n;
        }
        int glances() const { return env.server.countOf("plan.get") - looks(); }
        QString text(const QString &step) const { return row("s:s:s-release:upload/" + step).value("text").toString(); }
        QStringList keys() const
        {
            QStringList out;
            for (int i = 0; i < plan->rows()->rowCount(); ++i)
                out << plan->rows()->data(plan->rows()->index(i), PlanRows::KeyRole).toString();
            return out;
        }
    };

private slots:
    void everyStateSaysWhatItMeansAndNoFigureButCounts()
    {
        Env e;
        e.plan->unfold("s:s-release:upload");
        QCOMPARE(e.plan->counts().value("done").toInt(), 8);
        QCOMPARE(e.plan->counts().value("todo").toInt(), 1);
        QCOMPARE(e.plan->summary(), QString("3 groups \u00b7 5 goals \u00b7 16 steps"));
        QCOMPARE(e.plan->counts().value("running").toInt(), 3);
        QCOMPARE(e.plan->staleLine(), QString("1 said running, its agent stopped"));
        QVERIFY(e.text("design").startsWith("done "));
        QCOMPARE(e.text("tests"), QString("running \u00b7 test writer \u00b7 42 min"));
        QVERIFY(e.text("review").startsWith("waits for you \u00b7 since "));
        QCOMPARE(e.text("checks"), QString("failed"));
        QCOMPARE(e.row("s:s:s-release:upload/checks").value("note").toString(), QString("unit tests (linux) failed"));
        QVERIFY(e.row("s:s:s-release:upload/checks").value("said").toString().startsWith("the agent said done at "));
        QCOMPARE(e.text("docs"), QString("skipped"));
        QCOMPARE(e.text("tag"), QString("to come"));
        QCOMPARE(e.row("s:s:s-release:upload/pr").value("source").toString(), QString("pull request"));
        // Said running, and its agent does not work: not shown as running.
        const QVariantMap stale = e.row("s:a:s-certs/list-1");
        QVERIFY2(stale.value("text").toString().startsWith("said running at "), qPrintable(stale.value("text").toString()));
        QCOMPARE(stale.value("state").toString(), QString("stale"));
        for (int i = 0; i < e.plan->rows()->rowCount(); ++i)
            for (const QVariant &v : e.plan->rows()->at(i)) QVERIFY(!v.toString().contains('%'));
        QVERIFY(e.plan->sinceLine().startsWith("Since you looked 2 hours ago: "));
        QVERIFY(e.plan->sinceLine().contains("1 failed") && e.plan->sinceLine().contains("1 now waits"));
        QCOMPARE(e.plan->waits().size(), 3);
        QCOMPARE(e.plan->notes(), QStringList{"The tags of shop-web could not be read."});
    }

    // What is in work comes before what is finished; finished goals are one line, and those of a day are away.
    void finishedThingsComeAfterAndFold()
    {
        Env e("plan_versions");
        const QStringList keys = e.keys();
        QVERIFY(keys.indexOf("g:g4.13") < keys.indexOf("g:g4.14"));
        QVERIFY(!keys.contains("o:s:s-release:search"));
        QVERIFY(keys.indexOf("g:g4.14") < keys.indexOf("g:g4.12") || !keys.contains("g:g4.12"));
        e.plan->setShowFinished(true);
        QVERIFY(e.keys().contains("o:s:s-release:search"));
        QVERIFY(e.keys().indexOf("g:g4.12") > e.keys().indexOf("g:g4.14"));
        QVERIFY(!e.keys().contains("s:s:s-release:search/s-plan")); // folded to one line
        e.plan->toggle("s:s-release:search");
        QVERIFY(e.keys().contains("s:s:s-release:search/s-plan"));
    }

    void aNewReadingChangesOnlyWhatDiffersAndKeepsWhatIsOpen()
    {
        Env e;
        e.plan->toggle("a:s-upload"); // closed by the owner
        QSignalSpy reset(e.plan->rows(), &QAbstractItemModel::modelReset), inserted(e.plan->rows(), &QAbstractItemModel::rowsInserted),
            removed(e.plan->rows(), &QAbstractItemModel::rowsRemoved), changed(e.plan->rows(), &QAbstractItemModel::dataChanged);
        QJsonObject plan = e.env.daemon.plan;
        QJsonArray groups = plan.value("groups").toArray();
        QJsonObject group = groups.at(0).toObject();
        QJsonArray goals = group.value("goals").toArray();
        QJsonObject goal = goals.at(0).toObject();
        QJsonArray steps = goal.value("steps").toArray();
        QJsonObject step = steps.at(7).toObject();
        step.insert("title", "Tag v4.14.0 after the merge");
        steps.replace(7, step);
        goal.insert("steps", steps);
        goals.replace(0, goal);
        group.insert("goals", goals);
        groups.replace(0, group);
        plan.insert("groups", groups);
        e.env.daemon.plan = plan;
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.row("s:s:s-release:upload/tag").value("title").toString(), QString("Tag v4.14.0 after the merge"));
        QCOMPARE(reset.count() + inserted.count() + removed.count(), 0);
        QCOMPARE(changed.count(), 1);
        QVERIFY(!e.keys().contains("s:a:s-upload/work"));
    }

    // 50 goals with 2000 steps: one changed step is one changed line. A step id that comes twice does no harm.
    void manyStepsStayInPlaceAndAnIdTwiceDoesNoHarm()
    {
        Env e;
        const auto plan = [](int goals, int steps, const QString &title, bool twice) {
            QJsonArray all;
            for (int g = 0; g < goals; ++g) {
                QJsonArray list;
                for (int i = 0; i < steps; ++i)
                    list << QJsonObject{{"id", QString::number(twice && i == 1 ? 0 : i)}, {"title", g == 30 && i == 7 ? title : "step"}, {"state", "todo"}, {"source", "stated"}};
                all << QJsonObject{{"id", "g" + QString::number(g)}, {"title", "goal"}, {"steps", list}, {"total", steps}};
            }
            return QJsonObject{{"groups", QJsonArray{QJsonObject{{"id", "big"}, {"title", "Big"}, {"goals", all}}}}};
        };
        e.env.daemon.plan = plan(50, 40, "before", false);
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.plan->rows()->rowCount(), 1 + 50 * 41);
        QSignalSpy inserted(e.plan->rows(), &QAbstractItemModel::rowsInserted), removed(e.plan->rows(), &QAbstractItemModel::rowsRemoved),
            changed(e.plan->rows(), &QAbstractItemModel::dataChanged);
        e.env.daemon.plan = plan(50, 40, "after", false);
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.row("s:g30/7").value("title").toString(), QString("after"));
        QCOMPARE(changed.count(), 1);
        QCOMPARE(inserted.count() + removed.count(), 0);
        e.env.daemon.plan = plan(1, 3, "x", true);
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.plan->rows()->rowCount(), 5);
        e.env.daemon.plan = plan(1, 1, "x", false);
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.plan->rows()->rowCount(), 3);
        QCOMPARE(e.keys(), (QStringList{"g:big", "o:g0", "s:g0/0"}));
    }

    void whoAndSinceWhenAreTheirOwnParts()
    {
        Env e;
        const QVariantMap running = e.row("s:s:s-release:upload/tests");
        QCOMPARE(running.value("head").toString(), QString("running"));
        QCOMPARE(running.value("who").toString(), QString("test writer"));
        QCOMPARE(running.value("tail").toString(), QString("42 min"));
        QVERIFY(e.row("s:s:s-release:upload/review").value("tail").toString().startsWith("since "));
        e.plan->setClock([] { return QDateTime::fromString("2026-12-24T09:12:20Z", Qt::ISODate); });
        e.plan->refreshTimes();
        QCOMPARE(e.row("s:s:s-release:upload/tests").value("tail").toString(), QString("just now"));
        QJsonObject plan = e.env.daemon.plan;
        QString json = QString::fromUtf8(QJsonDocument(plan).toJson(QJsonDocument::Compact));
        json.replace("\"state\":\"running\",\"title\":\"Read the expiry dates\"", "\"state\":\"waiting\",\"waiting_for\":\"the CA\",\"title\":\"Read the expiry dates\"");
        e.env.daemon.plan = QJsonDocument::fromJson(json.toUtf8()).object();
        e.env.daemon.planChanged();
        QTRY_VERIFY(e.row("s:a:s-certs/list-1").value("text").toString().startsWith("said waiting for the CA"));
    }

    void aCountGoesToTheNextStepOfItsStateAndAClosedGoalSaysWhatIsWrong()
    {
        Env e;
        e.plan->toggle("s:s-release:upload");
        QCOMPARE(e.row("o:s:s-release:upload").value("alerts").toString(), QString("1 failed \u00b7 1 waits for you"));
        const int first = e.plan->next("running");
        QCOMPARE(first, e.plan->rows()->rowOf("s:s:s-release:upload/tests")); // its goal is opened
        QCOMPARE(e.plan->marked(), QString("s:s:s-release:upload/tests"));
        QCOMPARE(e.row("o:s:s-release:upload").value("alerts").toString(), QString());
        const int second = e.plan->next("running");
        QVERIFY(second > first);
        e.plan->next("running");
        QCOMPARE(e.plan->next("running"), first); // round
        QTRY_COMPARE(e.plan->marked(), QString()); // for a moment
    }

    void whatLeadsNowhereSaysSo()
    {
        Env e;
        QCOMPARE(e.plan->waits().at(0).toMap().value("action").toString(), QString()); // its agent is not here
        QCOMPARE(e.plan->waits().at(0).toMap().value("why").toString(), QString("its agent is gone"));
        QCOMPARE(e.plan->waits().at(1).toMap().value("action").toString(), QString("Show"));
        QCOMPARE(e.plan->waits().at(2).toMap().value("action").toString(), QString("Open"));
        QVERIFY(e.plan->changes().at(0).toMap().value("leads").toBool());
        QVERIFY(e.plan->reveal("o:2", "nothing") >= 0); // a hidden goal is shown
        QVERIFY(e.plan->showHidden());
    }

    void aPullRequestOpensItsPanelOnlyWhenTheAgentHoldsThatOne()
    {
        Env e;
        const auto take = [&](const QString &pr) {
            Session s = e.env.daemon.sessions["s3"];
            s.prUrl = pr;
            e.env.daemon.pushSession(s);
            QTRY_COMPARE(e.env.controller.session("s3")->prUrl, pr);
        };
        QString json = QString::fromUtf8(QJsonDocument(e.env.daemon.plan).toJson());
        e.env.daemon.plan = QJsonDocument::fromJson(json.replace("\"s-release\"", "\"s3\"").toUtf8()).object();
        e.env.daemon.planChanged();
        QTRY_VERIFY(e.plan->waits().at(2).toMap().value("session") == "s3");
        QSignalSpy agent(e.plan, &PlanController::agentRequested), link(e.plan, &PlanController::linkRequested);
        take("https://github.com/acme/shop-api/pull/4150");
        e.plan->open("s:s-release:upload", "pr");
        e.plan->open("s:s-release:upload", "checks");
        e.plan->openPull("s3", "https://github.com/acme/shop-api/pull/415");
        QCOMPARE(agent.size(), 0);
        QCOMPARE(link.size(), 3);
        take("https://github.com/acme/shop-api/pull/415");
        e.plan->open("s:s-release:upload", "pr");
        e.plan->open("s:s-release:upload", "checks");
        QCOMPARE(agent.size(), 2);
        QCOMPARE(link.size(), 3);
    }

    void aSeenThatFailedIsSentAgain()
    {
        Env e;
        e.plan->setRetry(50);
        e.env.daemon.planSeenFailures = 1;
        e.env.controller.setSection("usage");
        QTRY_COMPARE(e.env.server.countOf("plan.seen"), 2);
    }

    void aPageChangeThatIsNotTheOwnersIsNotSeen()
    {
        Env e;
        e.plan->keepUnseen();
        e.env.controller.selectAgent("s3");
        e.env.controller.setSection("usage");
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
    }

    void thePlanIsReadOnlyWhileShownAndSeenWhenItIsLeft()
    {
        Env e("plan", false);
        QSignalSpy events(e.env.controller.client(), &CoreClient::eventReceived);
        e.env.daemon.planChanged();
        QTRY_VERIFY(!events.isEmpty()); // the app has it
        e.env.controller.setSection("usage");
        QCOMPARE(e.looks(), 0);
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
        e.env.controller.setSection("plan");
        QTRY_COMPARE(e.looks(), 1);
        QTRY_VERIFY(e.plan->loaded());
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
        e.env.controller.selectAgent("s3"); // left
        QTRY_COMPARE(e.env.server.countOf("plan.seen"), 1);
        e.env.daemon.planChanged();
        QTRY_VERIFY(events.size() >= 2);
        e.env.controller.setSection("usage");
        QTRY_COMPARE(e.env.server.countOf("plan.seen"), 1);
        QCOMPARE(e.looks(), 1);
    }

    void aLeftScreenIsNotSeenBeforeItWasRead()
    {
        Env e("plan", false);
        e.env.daemon.planDeferred = true;
        e.env.controller.setSection("plan");
        QTRY_COMPARE(e.looks(), 1);
        e.env.controller.setSection("usage");
        e.env.controller.setSection("plan");
        e.env.controller.setSection("usage");
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
    }

    void aStepOpensWhatItStandsFor()
    {
        Env e;
        e.plan->unfold("s:s-release:upload");
        QSignalSpy agent(e.plan, &PlanController::agentRequested), worker(e.plan, &PlanController::workerRequested),
            link(e.plan, &PlanController::linkRequested);
        // The fixture's agent is not here: nothing to open.
        e.plan->open("s:s-release:upload", "tests");
        QCOMPARE(worker.size(), 0);
        e.plan->open("a:s-certs", "rel");
        QCOMPARE(link.size(), 1);
        QCOMPARE(link[0][0].toString(), QString("https://github.com/acme/shop-api/releases/tag/v4.13.0"));
        // An agent that is gone opens nothing; the pull request is still on GitHub.
        e.plan->open("s:s-release:upload", "design");
        QCOMPARE(agent.size(), 0);
        e.plan->open("s:s-release:upload", "pr");
        QCOMPARE(link.size(), 2);
        QVERIFY(e.plan->reveal("s:s-release:upload", "tag") >= 0);
        QCOMPARE(e.plan->reveal("s:s-release:upload", "nothing") >= 0, true); // its goal
        QCOMPARE(e.plan->reveal("gone", "tag"), -1);
        // With the agent here: its subagent in the workers panel, its pull request in that panel.
        QString json = QString::fromUtf8(QJsonDocument(e.env.daemon.plan).toJson());
        e.env.daemon.plan = QJsonDocument::fromJson(json.replace("\"s-release\"", "\"s3\"").toUtf8()).object();
        e.env.daemon.planChanged();
        QTRY_VERIFY(e.row("s:s:s-release:upload/pr").value("openable").toBool() && e.plan->waits().at(1).toMap().value("session") == "s3");
        e.plan->open("s:s-release:upload", "tests");
        QCOMPARE(worker.size(), 1);
        QCOMPARE(worker[0][0].toString(), QString("s3"));
        QCOMPARE(worker[0][1].toString(), QString("a-12"));
    }

    void askingForThePlanTypesItOnceAndSaysWhyNot()
    {
        Env e;
        e.plan->ask("s3");
        QVERIFY(e.plan->askState("s3").contains("not open"));
        QCOMPARE(e.env.daemon.planAsks.size(), 0);
        StubTerminals terminals;
        e.env.controller.question()->setTerminals(&terminals);
        e.plan->ask("s3");
        e.plan->ask("s3");
        QTRY_COMPARE(e.plan->askState("s3"), QString("Asked."));
        QCOMPARE(e.env.daemon.planAsks.size(), 1);
        QCOMPARE(terminals.all(), QString("\x1b[200~State your plan.\x1b[201~\r"));
        e.env.controller.question()->setTerminals(nullptr);
    }

    void theOwnersAdditionsAreSentAsTheyAreMade()
    {
        Env e;
        e.plan->edit({{"op", "add_goal"}, {"group", "g1"}, {"title", "Ship it"}});
        e.plan->drop("a:s-upload", "o:o:1"); // onto the owner's goal
        e.plan->drop("a:s-certs", "g:o:3");  // into a group
        e.plan->drop("a:s-certs", "o:a:s-certs");
        QTRY_COMPARE(e.env.daemon.planEdits.size(), 3);
        QCOMPARE(e.env.daemon.planEdits[1], (QJsonObject{{"op", "assign"}, {"session_id", "s-upload"}, {"goal", "o:1"}}));
        QCOMPARE(e.env.daemon.planEdits[2], (QJsonObject{{"op", "move"}, {"id", "a:s-certs"}, {"group", "o:3"}}));
        e.env.daemon.planEditFailure = {-32005, "the owner did not make this"};
        e.plan->edit({{"op", "delete"}, {"id", "g1"}});
        QTRY_COMPARE(e.plan->problem(), QString("the owner did not make this"));
    }

    // With the screen closed only the mark is read: no looking, at most once a minute, and not while minimised.
    void theMarkIsReadWithoutLookingAndNotWhileMinimised()
    {
        Env e("plan", false);
        QTRY_COMPARE(e.plan->waitCount(), 3); // at the connection
        QCOMPARE(e.glances(), 1);
        e.plan->setIdleGap(300);
        QSignalSpy events(e.env.controller.client(), &CoreClient::eventReceived);
        e.env.daemon.planChanged();
        e.env.daemon.planChanged();
        QTRY_VERIFY(events.size() >= 2);
        QCOMPARE(e.glances(), 1); // within the minute
        QTRY_COMPARE(e.glances(), 2);
        e.env.controller.setWindowShown(false);
        e.env.daemon.planChanged();
        QTRY_VERIFY(events.size() >= 3);
        QTest::qWait(400); // the gap is over: still nothing
        QCOMPARE(e.glances(), 2);
        e.env.controller.setWindowShown(true);
        QTRY_COMPARE(e.glances(), 3);
        QCOMPARE(e.looks(), 0);
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
        // What the mark read is not what the owner saw.
        e.env.daemon.planDeferred = true;
        e.env.controller.selectAgent("");
        e.env.controller.setSection("plan");
        QTRY_COMPARE(e.looks(), 1);
        e.env.controller.setSection("usage");
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
    }

    void doneStepsOfAGoalInWorkAreOneLine()
    {
        Env e;
        QCOMPARE(e.row("d:s:s-release:upload").value("title").toString(), QString("3 done"));
        QVERIFY(!e.keys().contains("s:s:s-release:upload/design"));
        QVERIFY(e.plan->reveal("s:s-release:upload", "design") >= 0); // going to one opens them
        QVERIFY(e.keys().contains("s:s:s-release:upload/design"));
        QCOMPARE(e.row("d:s:s-release:upload").value("open").toBool(), true);
        e.plan->unfold("s:s-release:upload"); // and they close again
        QVERIFY(!e.keys().contains("s:s:s-release:upload/design"));
    }

    void askingWhileTheAgentAsksTypesNothing()
    {
        Env e;
        StubTerminals terminals;
        e.env.controller.question()->setTerminals(&terminals);
        e.plan->ask("s2");
        QCOMPARE(e.plan->askState("s2"), QString("The agent asks something. Nothing was sent."));
        QCOMPARE(e.env.daemon.planAsks.size(), 0);
        e.plan->ask("s3");
        QTRY_COMPARE(e.plan->askState("s3"), QString("Asked."));
        e.plan->ask("s3"); // pressed again: it was asked
        QCOMPARE(e.env.daemon.planAsks.size(), 1);
        e.env.controller.question()->setTerminals(nullptr);
    }

    void whatTheAppDoesNotKnowShowsAsItsWord()
    {
        Env e;
        QJsonObject step{{"id", "a"}, {"title", "t"}, {"state", "paused"}, {"source", "calendar"}};
        QJsonObject gone{{"id", "b"}, {"title", "u"}, {"state", "running"}, {"source", "tag"}, {"session_id", "gone"}, {"link", QJsonObject{{"kind", "tag"}, {"text", "v1"}}}};
        e.env.daemon.plan = QJsonObject{
            {"groups", QJsonArray{QJsonObject{{"id", "g"}, {"title", "G"}, {"goals", QJsonArray{QJsonObject{{"id", "x"}, {"title", "X"}, {"total", 2}, {"steps", QJsonArray{step, gone}}}}}}}},
            {"waits", QJsonArray{QJsonObject{{"kind", "deploy"}, {"session_id", "s3"}, {"title", "Ship"}, {"since", "2026-12-24T09:00:00Z"}}}}};
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.row("s:x/a").value("text").toString(), QString("paused"));
        QCOMPARE(e.row("s:x/a").value("source").toString(), QString("calendar"));
        QCOMPARE(e.row("s:x/b").value("openable").toBool(), false);
        const QVariantMap wait = e.plan->waits().at(0).toMap();
        QCOMPARE(wait.value("text").toString(), QString("deploy"));
        QCOMPARE(wait.value("why").toString(), QString());
        e.env.daemon.plan = QJsonObject{{"nothing", "here"}};
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.plan->problem(), QString("The plan could not be read."));
        QCOMPARE(e.row("s:x/a").value("text").toString(), QString("paused")); // what was read stays
    }

    void anOlderCoreShowsNothing()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedPlan("plan"); d.capabilities.removeAll("plan"); });
        QVERIFY(env.connected());
        env.controller.setSection("plan");
        QTest::qWait(100);
        QVERIFY(!env.controller.plan()->supported());
        QCOMPARE(env.server.countOf("plan.get"), 0);
    }
};

QTEST_MAIN(TstPlan)
#include "tst_plan.moc"
