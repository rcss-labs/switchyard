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
            QTRY_VERIFY(plan->loaded());
        }
        QVariantMap row(const QString &key) const { return plan->rows()->at(plan->rows()->rowOf(key)); }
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
        QCOMPARE(e.plan->counts().value("done").toInt(), 8);
        QCOMPARE(e.plan->counts().value("todo").toInt(), 1);
        QCOMPARE(e.plan->summary(), QString("3 groups \u00b7 5 goals \u00b7 16 steps"));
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
        QCOMPARE(e.plan->otherWaits(), 2);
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

    void thePlanIsReadOnlyWhileShownAndSeenWhenItIsLeft()
    {
        Env e("plan", false);
        QSignalSpy events(e.env.controller.client(), &CoreClient::eventReceived);
        e.env.daemon.planChanged();
        QTRY_VERIFY(!events.isEmpty()); // the app has it
        e.env.controller.setSection("usage");
        QCOMPARE(e.env.server.countOf("plan.get"), 0);
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
        e.env.controller.setSection("plan");
        QTRY_COMPARE(e.env.server.countOf("plan.get"), 1);
        QTRY_VERIFY(e.plan->loaded());
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
        e.env.controller.selectAgent("s3"); // left
        QTRY_COMPARE(e.env.server.countOf("plan.seen"), 1);
        e.env.daemon.planChanged();
        QTRY_VERIFY(events.size() >= 2);
        e.env.controller.setSection("usage");
        QTRY_COMPARE(e.env.server.countOf("plan.seen"), 1);
        QCOMPARE(e.env.server.countOf("plan.get"), 1);
    }

    void aLeftScreenIsNotSeenBeforeItWasRead()
    {
        Env e("plan", false);
        e.env.daemon.planDeferred = true;
        e.env.controller.setSection("plan");
        QTRY_COMPARE(e.env.server.countOf("plan.get"), 1);
        e.env.controller.setSection("usage");
        e.env.controller.setSection("plan");
        e.env.controller.setSection("usage");
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
    }

    void aStepOpensWhatItStandsFor()
    {
        Env e;
        QSignalSpy agent(e.plan, &PlanController::agentRequested), worker(e.plan, &PlanController::workerRequested),
            link(e.plan, &PlanController::linkRequested);
        e.plan->open("s:s-release:upload", "tests"); // done by a subagent: the workers panel, at it
        QCOMPARE(worker.size(), 0 + (e.env.controller.session("s-release") ? 1 : 0));
        e.plan->open("a:s-certs", "rel");
        QCOMPARE(link.size(), 1);
        QCOMPARE(link[0][0].toString(), QString("https://github.com/acme/shop-api/releases/tag/v4.13.0"));
        // An agent that is gone opens nothing; the pull request is still on GitHub.
        e.plan->open("s:s-release:upload", "design");
        QCOMPARE(agent.size(), 0);
        e.plan->open("s:s-release:upload", "pr");
        QCOMPARE(link.size(), 2);
        QCOMPARE(e.plan->reveal("s:s-release:upload", "tag") >= 0, true);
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
