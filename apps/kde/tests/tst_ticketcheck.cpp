// "Ready for an agent?" (spec 0.1.12, 27).
#include <QSignalSpy>

#include "coreenv.h"
#include "models/inboxreader.h"
#include "models/ticketcheck.h"

using namespace sy;

static QJsonObject checked(const QString &item, const QString &state, const QStringList &missing = {}, const QString &action = "comment")
{
    QJsonObject ask{{"whom", "Dana Levi"}};
    if (!action.isEmpty()) ask.insert("action", action);
    else ask.insert("blocked", "The token may not write comments.");
    return {{"item_id", item}, {"state", state}, {"found", QJsonArray{"The repository is clear: infra"}},
            {"missing", QJsonArray::fromStringList(missing)}, {"question", missing.isEmpty() ? QString() : "Which region?"}, {"ask", ask}};
}

class TstTicketCheck : public QObject {
    Q_OBJECT
    static QString state(AppController &c) { return c.ticketCheck()->card().value("state").toString(); }
    static void open(CoreEnv &env, const QString &id)
    {
        env.controller.reader()->open(id);
        QTRY_VERIFY(!env.controller.reader()->loading());
    }
private slots:
    void anOpenedTicketIsAskedAboutOnceAndAgainWhenItChanges()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.checks["i1"] = checked("i1", "ready", {"How fast?"}); });
        QVERIFY(env.connected());
        TicketCheckController *t = env.controller.ticketCheck();
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("inbox.ready"), 0); // nothing for what nobody opened
        open(env, "i1");
        QTRY_COMPARE(state(env.controller), QString("ready"));
        QCOMPARE(t->card().value("headline").toString(), QString("1 thing missing"));
        env.server.pushEvent({{"type", "inbox_changed"}, {"data", QJsonObject{}}});
        QTest::qWait(150);
        QCOMPARE(env.server.countOf("inbox.ready"), 1);
        env.daemon.inbox["i1"].updatedAt = env.daemon.inbox["i1"].updatedAt.addSecs(60);
        env.server.pushEvent({{"type", "inbox_changed"}, {"data", QJsonObject{}}});
        QTRY_COMPARE(env.server.countOf("inbox.ready"), 2);
        t->again();
        QTRY_COMPARE(env.server.countOf("inbox.ready"), 3);
        QCOMPARE(env.server.requests().last().second.value("refresh").toBool(), true);
    }

    void aLateAnswerNeverReplacesTheEventAfterIt()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.readyDeferred = true; });
        QVERIFY(env.connected());
        open(env, "i1");
        QTRY_COMPARE(env.server.countOf("inbox.ready"), 1);
        env.server.pushEvent({{"type", "ticket_check_changed"}, {"data", checked("i1", "ready")}});
        QTRY_COMPARE(state(env.controller), QString("ready"));
        QVERIFY(env.server.release("inbox.ready", FakeReply::ok(checked("i1", "working"))));
        QTest::qWait(100);
        QCOMPARE(state(env.controller), QString("ready"));
    }

    void askingIsSentOnceAndTheTextStaysWhenItFails()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.checks["i1"] = checked("i1", "ready", {"Which region?"}); });
        QVERIFY(env.connected());
        TicketCheckController *t = env.controller.ticketCheck();
        open(env, "i1");
        QTRY_COMPARE(t->card().value("text").toString(), QString("Which region?"));
        t->setText("i1", "Which region and account?");
        env.daemon.actFailure = {error_code::ConnectorRefused, "Jira refuses: you may not comment here."};
        t->ask();
        QTRY_VERIFY(t->card().value("error").toString().contains("Jira refuses"));
        QCOMPARE(t->card().value("text").toString(), QString("Which region and account?"));
        env.daemon.actFailure.reset();
        env.daemon.acts.clear();
        t->ask();
        t->ask(); // a double click
        QTRY_VERIFY(!t->card().value("askedAt").toString().isEmpty());
        QCOMPARE(env.daemon.acts.size(), 1);
        QCOMPARE(env.daemon.acts[0].value("value").toString(), QString("Which region and account?"));
        QCOMPARE(env.daemon.acts[0].value("asks").toBool(), true);
        QCOMPARE(t->card().value("error").toString(), QString()); // the note went with its cause
        t->ask();
        QTest::qWait(100);
        QCOMPARE(env.daemon.acts.size(), 1);
    }

    void aChangedQuestionThatWasNotPostedIsNamedAtQuit()
    {
        CoreEnv env([](FakeDaemon &d) {
            d.seedCare();
            d.checks["i1"] = checked("i1", "ready", {"Which region?"});
            d.checks["i2"] = checked("i2", "ready", {"x"}, "");
        });
        QVERIFY(env.connected());
        TicketCheckController *t = env.controller.ticketCheck();
        const auto named = [&] { return env.controller.unsavedWork().contains("question for a ticket"); };
        open(env, "i1");
        QTRY_COMPARE(t->card().value("text").toString(), QString("Which region?"));
        QVERIFY(!named()); // the proposed one is Core's own
        t->setText("i1", "Which region and account?");
        QVERIFY(named());
        t->setText("i1", "Which region?");
        QVERIFY(!named());
        t->setText("i1", "Which region and account?");
        t->ask();
        QTRY_VERIFY(!t->card().value("askedAt").toString().isEmpty());
        QVERIFY(!named());
        open(env, "i2"); // may not be posted at all
        QTRY_COMPARE(t->card().value("item").toString(), QString("i2"));
        t->setText("i2", "Something else");
        QVERIFY(!named());
    }

    void withoutRightToWriteTheReasonIsSaidAndNothingSent()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.checks["i1"] = checked("i1", "ready", {"x"}, ""); });
        QVERIFY(env.connected());
        open(env, "i1");
        TicketCheckController *t = env.controller.ticketCheck();
        QTRY_COMPARE(t->card().value("blocked").toString(), QString("The token may not write comments."));
        QVERIFY(!t->card().value("canAsk").toBool());
        t->ask();
        QTest::qWait(100);
        QVERIFY(env.daemon.acts.isEmpty());
    }

    void switchedOffOrAnOlderCoreThereIsNoCard()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.checks["i1"] = checked("i1", "ready"); });
        QVERIFY(env.connected());
        open(env, "i1");
        QTRY_COMPARE(state(env.controller), QString("ready"));
        env.daemon.checks["i1"] = QJsonObject{{"item_id", "i1"}, {"state", "off"}, {"found", QJsonArray()}, {"missing", QJsonArray()}};
        env.controller.call("settings.save", {{"settings", QVariantMap{{"ticket_check", false}}}}, {});
        QTRY_VERIFY(env.controller.ticketCheck()->card().isEmpty());

        CoreEnv older([](FakeDaemon &d) { d.seedCare(); d.capabilities.removeAll("ticket_check"); });
        QVERIFY(older.connected());
        open(older, "i1");
        QTest::qWait(150);
        QCOMPARE(older.server.countOf("inbox.ready"), 0);
        QVERIFY(older.controller.ticketCheck()->card().isEmpty());
    }
};

QTEST_MAIN(TstTicketCheck)
#include "tst_ticketcheck.moc"
