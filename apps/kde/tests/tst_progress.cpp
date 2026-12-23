// How far each agent is (spec 0.1.12, 24).
#include <QSignalSpy>

#include "coreenv.h"
#include "models/progress.h"

using namespace sy;

static QVariant row(AppController &c, const QString &id, const char *role)
{
    auto *model = c.agents();
    const int r = model->roleNames().key(role, -1);
    for (int i = 0; i < model->rowCount(); ++i)
        if (model->index(i, 0).data(model->roleNames().key("agentId")).toString() == id) return model->index(i, 0).data(r);
    return {};
}

static QJsonObject steps(int count, int done)
{
    QJsonArray out;
    for (int i = 0; i < count; ++i)
        out << QJsonObject{{"text", QStringLiteral("Step %1").arg(i)}, {"state", i < done ? "done" : i == done ? "in_progress" : "pending"}};
    return QJsonObject{{"lists", QJsonArray{QJsonObject{{"worker", "main"}, {"steps", out}},
                                            QJsonObject{{"worker", "a1"}, {"role", "reviewer"}, {"steps", out}}}}};
}

class TstProgress : public QObject {
    Q_OBJECT
private slots:
    void aRowSaysWhatTheAgentDoesAndHowFarItsListIs()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); });
        QVERIFY(env.connected());
        QVERIFY(env.controller.progress()->supported());
        QCOMPARE(row(env.controller, "s3", "progressLine").toString(), QString("Writing the tests for files over 2 GB"));
        QCOMPARE(row(env.controller, "s3", "progressDone").toInt(), 2);
        QCOMPARE(row(env.controller, "s3", "progressTotal").toInt(), 4);
        QVERIFY(row(env.controller, "s3", "workingSince").toDouble() > 0);
        // Without a list: the last action, and no bar.
        RunProgress run;
        run.activity = "Runs: cargo test upload";
        env.daemon.report("s3", run);
        QTRY_COMPARE(row(env.controller, "s3", "progressLine").toString(), QString("Runs: cargo test upload"));
        QCOMPARE(row(env.controller, "s3", "progressTotal").toInt(), 0);
    }

    void reportsOfManyAgentsRedrawNothingElse()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); });
        QVERIFY(env.connected());
        QSignalSpy counts(&env.controller, &AppController::countsChanged);
        RunProgress run;
        for (int i = 0; i < 50; ++i) {
            run.activity = QStringLiteral("Reads file %1").arg(i);
            env.daemon.report("s3", run);
        }
        QTRY_COMPARE(row(env.controller, "s3", "progressLine").toString(), QString("Reads file 49"));
        QCOMPARE(counts.size(), 0);
    }

    void theListIsReadWhileItIsShownAndLongDoneStepsFold()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.progressLists["s3"] = steps(20, 7); });
        QVERIFY(env.connected());
        ProgressController *p = env.controller.progress();
        QCOMPARE(env.server.countOf("sessions.progress"), 0);
        p->watch("s3");
        QTRY_COMPARE(p->card().value("lists").toList().size(), 2);
        const QVariantMap main = p->card().value("lists").toList()[0].toMap();
        QCOMPARE(main.value("folded").toInt(), 7);
        QCOMPARE(main.value("steps").toList().size(), 13);
        QCOMPARE(p->card().value("lists").toList()[1].toMap().value("heading").toString(), QString("reviewer"));
        p->unfold("main");
        QCOMPARE(p->card().value("lists").toList()[0].toMap().value("steps").toList().size(), 20);
        // More steps than are sent.
        RunProgress run = *env.daemon.sessions["s3"].progress;
        run.total = 34;
        env.daemon.report("s3", run);
        QTRY_COMPARE(p->card().value("lists").toList()[0].toMap().value("more").toInt(), 14);
        p->unwatch("s3");
        env.server.clearLog();
        run.done = 9;
        env.daemon.report("s3", run);
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("sessions.progress"), 0);
    }

    void anOlderListNeverReplacesANewerOne()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.progressDeferred = true; });
        QVERIFY(env.connected());
        ProgressController *p = env.controller.progress();
        p->watch("s3");
        QTRY_COMPARE(env.server.countOf("sessions.progress"), 1);
        RunProgress run = *env.daemon.sessions["s3"].progress;
        run.done = 3;
        env.daemon.report("s3", run);
        QTRY_COMPARE(env.server.countOf("sessions.progress"), 2);
        auto texts = [&] { return p->card().value("lists").toList().value(0).toMap().value("steps").toList().size(); };
        // The oldest is answered first; its answer is taken, and then the newer one.
        QVERIFY(env.server.release("sessions.progress", FakeReply::ok(steps(2, 0))));
        QTRY_COMPARE(texts(), 2);
        QVERIFY(env.server.release("sessions.progress", FakeReply::ok(steps(3, 0))));
        QTRY_COMPARE(texts(), 3);
        // One for an agent no longer shown is dropped.
        run.done = 4;
        env.daemon.report("s3", run);
        QTRY_COMPARE(env.server.countOf("sessions.progress"), 3);
        p->watch("s1");
        QVERIFY(env.server.release("sessions.progress", FakeReply::ok(steps(9, 0))));
        QTest::qWait(100);
        QVERIFY(p->card().value("lists").toList().isEmpty());
    }

    void theNoteAboutTheSettingGoesWhenItsCauseGoes()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); });
        QVERIFY(env.connected());
        ProgressController *p = env.controller.progress();
        QVERIFY(!p->offHint());
        RunProgress none;
        none.activity = "Reads src/main.rs";
        env.daemon.report("s3", none);
        QTest::qWait(100);
        QVERIFY(!p->offHint()); // the setting is on
        env.controller.call("settings.save", {{"settings", QVariantMap{{"step_lists", false}}}}, {});
        QTRY_VERIFY(p->offHint());
        RunProgress list;
        list.hasList = true;
        list.total = 1;
        env.daemon.report("s3", list);
        QTRY_VERIFY(!p->offHint());
    }

    void anOlderCoreShowsNothingNew()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.capabilities.removeAll("progress"); });
        QVERIFY(env.connected());
        QVERIFY(!env.controller.progress()->supported());
        env.controller.progress()->watch("s3");
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("sessions.progress"), 0);
    }
};

QTEST_MAIN(TstProgress)
#include "tst_progress.moc"
