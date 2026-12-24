// An agent that seems to go in circles (spec 0.1.13, 25), and the words the owner sends to a working agent.
#include "coreenv.h"
#include <QSignalSpy>

#include "models/circles.h"
#include "models/collisions.h"
#include "models/tell.h"
#include "stubterminals.h"

using namespace sy;

static const QString kPasted = "\x1b[200~Try another port.\x1b[201~\r";

class TstCircles : public QObject {
    Q_OBJECT
    static QVariantMap bar(AppController &c) { return c.circles()->bar("s3", c.circles()->now()); }
    static void change(CoreEnv &env, const std::function<void(Session &)> &edit)
    {
        Session s = env.daemon.sessions["s3"];
        edit(s);
        env.daemon.pushSession(s);
    }
private slots:
    void theBarSaysInNumbersWhatHappensAndItIsFineHolds()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedWatch(); });
        QVERIFY(env.connected());
        QCOMPARE(bar(env.controller).value("headline").toString(), QString("This agent seems to go in circles for 24 min"));
        QCOMPARE(bar(env.controller).value("sentence").toString(),
                 QString("The same command failed 6 times with the same error. Nothing in the code changed since the fourth try."));
        QCOMPARE(bar(env.controller).value("sample").toString(), env.daemon.sessions["s3"].circles->sample);
        change(env, [](Session &s) { s.circles->kind = "no_change"; s.circles->calls = 55; s.circles->sample.clear(); });
        QTRY_COMPARE(bar(env.controller).value("sentence").toString(), QString("It has worked for 24 minutes and 55 steps, and no file changed."));
        env.controller.circles()->setQuiet("s3", true);
        QTRY_VERIFY(bar(env.controller).isEmpty());
        QCOMPARE(env.server.countOf("sessions.circles_quiet"), 1);
        env.controller.circles()->setQuiet("s3", false);
        QTRY_VERIFY(!bar(env.controller).isEmpty());
        change(env, [](Session &s) { s.state = SessionState::Done; });
        QTRY_VERIFY(bar(env.controller).isEmpty());
    }

    void theTriesFollowTheCountAndAnOlderListIsNotShown()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedWatch(); d.triesDeferred = true; });
        QVERIFY(env.connected());
        CirclesController *c = env.controller.circles();
        c->watchTries("s3");
        QTRY_COMPARE(env.server.countOf("sessions.circles"), 1);
        change(env, [](Session &s) { s.circles->tries = 7; });
        QTRY_COMPARE(env.server.countOf("sessions.circles"), 2);
        QJsonArray two = env.daemon.circleTries["s3"];
        while (two.size() > 2) two.removeLast();
        QVERIFY(env.server.release("sessions.circles", FakeReply::ok(QJsonObject{{"tries", two}})));
        QTRY_COMPARE(c->tries().size(), 2);
        QCOMPARE(c->tries()[0].toMap().value("changed").toString(), QString("files changed before this try"));
        QVERIFY(env.server.release("sessions.circles", FakeReply::ok(QJsonObject{{"tries", env.daemon.circleTries["s3"]}})));
        QTRY_COMPARE(c->tries().size(), 6);
    }

    void wordsAreSentOnceWithReturnAndKeptWhenTheyCannotGo()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedWatch(); });
        QVERIFY(env.connected());
        TellController *t = env.controller.tell();
        t->setText("circles:s3", "Try another port.");
        t->send("s3", "circles:s3"); // no terminal here
        QVERIFY(t->problem("circles:s3").contains("not open"));
        QCOMPARE(env.daemon.tells.size(), 0);
        StubTerminals terminals;
        env.controller.question()->setTerminals(&terminals);
        env.daemon.tellFailure = {error_code::Conflict, "The agent asks something in its terminal."};
        t->send("s3", "circles:s3");
        QTRY_COMPARE(t->problem("circles:s3"), QString("The agent asks something in its terminal."));
        QCOMPARE(t->text("circles:s3"), QString("Try another port."));
        QVERIFY(terminals.typed.isEmpty());
        env.daemon.tellFailure.reset();
        env.daemon.tells.clear();
        t->send("s3", "circles:s3");
        t->send("s3", "circles:s3"); // a double click
        QTRY_VERIFY(t->wasSent("circles:s3"));
        QCOMPARE(env.daemon.tells.size(), 1);
        QCOMPARE(terminals.all(), kPasted);
        QCOMPARE(t->text("circles:s3"), QString());
        QCOMPARE(t->problem("circles:s3"), QString());
        env.controller.question()->setTerminals(nullptr);
    }

    void aChoiceThatCannotBeKeptIsSaid()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedWatch(); d.seedCollisions(); d.quietFails = true; });
        QVERIFY(env.connected());
        QSignalSpy said(&env.controller, &AppController::errorMessage);
        env.controller.circles()->setQuiet("s3", true);
        QTRY_COMPARE(said.count(), 1);
        QCOMPARE(said[0][0].toString(), QString("it could not be kept"));
        env.controller.collisions()->quiet("c1", "pair");
        QTRY_COMPARE(said.count(), 2);
    }

    void anOlderCoreShowsNothing()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedWatch(); d.capabilities.removeAll("circles"); });
        QVERIFY(env.connected());
        QVERIFY(!env.controller.circles()->supported());
        QVERIFY(bar(env.controller).isEmpty());
    }
};

QTEST_MAIN(TstCircles)
#include "tst_circles.moc"
