// "What agents should know" (spec 0.1.12, 34).
#include <QSignalSpy>

#include "coreenv.h"
#include "models/teach.h"

using namespace sy;

static const QString kRepo = "/home/sam/IdeaProjects/infra";

static QJsonObject entry(const QString &id, const QString &state = "open", const QString &line = "Use pnpm for every package command.")
{
    return {{"id", id}, {"said", "use pnpm, not npm"}, {"conversations", 4}, {"line", line}, {"state", state}};
}
static QJsonObject view(const QJsonArray &entries, const QString &state = "idle", const QString &project = kRepo)
{
    return {{"project", project}, {"state", state}, {"days", 30}, {"entries", entries}};
}

class TstTeach : public QObject {
    Q_OBJECT
    static QVariantList entries(TeachController *t) { return t->view().value("entries").toList(); }
private slots:
    void anEntryIsAddedByOneClickWithTheLineOnScreen()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.teachViews[kRepo] = view(QJsonArray{entry("e1"), entry("e2", "refused")}); });
        QVERIFY(env.connected());
        TeachController *t = env.controller.teach();
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("teach.list"), 0); // nothing is looked at unasked
        t->open(kRepo);
        QTRY_COMPARE(entries(t).size(), 1);
        QCOMPARE(t->view().value("refused").toList().size(), 1);
        t->setLine(kRepo, "e1", "Use pnpm.");
        env.daemon.teachFailure = {error_code::Conflict, "The commit was refused: lint-staged failed."};
        t->add("e1");
        QTRY_VERIFY(entries(t)[0].toMap().value("error").toString().contains("lint-staged"));
        QCOMPARE(entries(t)[0].toMap().value("line").toString(), QString("Use pnpm.")); // typed text is kept
        env.daemon.teachFailure.reset();
        env.daemon.teachCalls.clear();
        t->add("e1");
        t->add("e1");
        QTRY_COMPARE(entries(t)[0].toMap().value("state").toString(), QString("pull_request"));
        QCOMPARE(env.daemon.teachCalls.size(), 1);
        QCOMPARE(env.daemon.teachCalls[0].value("line").toString(), QString("Use pnpm."));
        QCOMPARE(entries(t)[0].toMap().value("error").toString(), QString());
        QCOMPARE(entries(t)[0].toMap().value("words").toString(), QString("In pull request #7"));
        t->refuse("e2", true);
        QTRY_COMPARE(entries(t).size(), 2);
    }

    void theCountFollowsAndAnotherProjectsAnswerIsNotShown()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.teachDeferred = true; });
        QVERIFY(env.connected());
        TeachController *t = env.controller.teach();
        t->open(kRepo);
        QTRY_COMPARE(env.server.countOf("teach.list"), 1);
        t->open("/home/sam/other");
        QTRY_COMPARE(env.server.countOf("teach.list"), 2);
        QVERIFY(env.server.release("teach.list", FakeReply::ok(view(QJsonArray{entry("e1")}))));
        QTest::qWait(100);
        QVERIFY(entries(t).isEmpty());
        QCOMPARE(t->view().value("project").toString(), QString("/home/sam/other"));
        env.server.pushEvent({{"type", "teach_changed"}, {"data", QJsonObject{{"project", kRepo}, {"open", 3}}}});
        QTRY_COMPARE(t->count(kRepo), 3);
        env.server.pushEvent({{"type", "teach_changed"}, {"data", QJsonObject{{"project", kRepo}, {"open", 0}}}});
        QTRY_COMPARE(t->count(kRepo), 0);
        QCOMPARE(env.server.countOf("teach.list"), 2); // only the shown project is read again
    }

    void aLateErrorStaysWithItsProject()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.teachDeferred = true; });
        QVERIFY(env.connected());
        TeachController *t = env.controller.teach();
        t->open(kRepo);
        QTRY_COMPARE(env.server.countOf("teach.list"), 1);
        t->open("/home/sam/other");
        QTRY_COMPARE(env.server.countOf("teach.list"), 2);
        QVERIFY(env.server.release("teach.list", FakeReply::error(error_code::Internal, "infra could not be read")));
        QTest::qWait(100);
        QCOMPARE(t->view().value("project").toString(), QString("/home/sam/other"));
        QCOMPARE(t->view().value("problem").toString(), QString());
    }

    void aChangedLineThatWasNotAddedIsNamedAtQuit()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.teachViews[kRepo] = view(QJsonArray{entry("e1"), entry("e2", "refused")}); });
        QVERIFY(env.connected());
        TeachController *t = env.controller.teach();
        t->open(kRepo);
        QTRY_COMPARE(entries(t).size(), 1);
        const auto named = [&] { return env.controller.unsavedWork().contains("line for agents"); };
        t->setLine(kRepo, "e2", "Cannot be added: refused.");
        t->setLine(kRepo, "e1", "Use pnpm for every package command."); // as proposed
        QVERIFY(!named());
        t->setLine(kRepo, "e1", "Use pnpm.");
        QVERIFY(named());
        t->add("e1");
        QTRY_COMPARE(entries(t)[0].toMap().value("state").toString(), QString("pull_request"));
        QVERIFY(!named());
    }

    void theJumpFieldOffersTheProjectsOfThisComputerWithTheCapabilityOnly()
    {
        auto offered = [](AppController &c) {
            QStringList ids;
            for (const auto &e : c.jump("what agents should know", {}))
                if (e.toMap().value("kind") == "teach") ids << e.toMap().value("id").toString();
            return ids;
        };
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); });
        QVERIFY(env.connected());
        QTRY_VERIFY(offered(env.controller).contains(kRepo));
        CoreEnv older([](FakeDaemon &d) { d.seedCare(); d.capabilities.removeAll("teach"); });
        QVERIFY(older.connected());
        QVERIFY(offered(older.controller).isEmpty());
    }
};

QTEST_MAIN(TstTeach)
#include "tst_teach.moc"
