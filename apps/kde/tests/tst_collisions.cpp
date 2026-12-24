// Two agents that change the same file (spec 0.1.13, 36).
#include "coreenv.h"
#include "models/collisions.h"
#include "models/tell.h"
#include "stubterminals.h"

using namespace sy;

class TstCollisions : public QObject {
    Q_OBJECT
    static QVariantMap card(AppController &c) { return c.collisions()->cards().value(0).toMap(); }
    static void edit(CoreEnv &env, const QString &key, const QJsonValue &value)
    {
        QJsonObject o = env.daemon.collisions.at(0).toObject();
        o.insert(key, value);
        env.daemon.collisions.replace(0, o);
        env.server.pushEvent({{"type", "collisions_changed"}, {"data", QJsonObject{}}});
    }
private slots:
    void theCardSaysWhoChangesWhatAndWhatWillHappen()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCollisions(); });
        QVERIFY(env.connected());
        QTRY_VERIFY(!env.controller.collisions()->cards().isEmpty());
        const QVariantMap c = card(env.controller);
        QCOMPARE(c.value("headline").toString(), QString("src/client.rs is changed by two agents"));
        QCOMPARE(c.value("verdict").toString(), QString("They will collide when the second one is merged."));
        const QVariantMap first = c.value("sides").toList().value(0).toMap();
        QCOMPARE(first.value("line").toString(), QString("Lines 40 to 62"));
        QCOMPARE(first.value("state").toString(), QString("Pull request open"));
        QCOMPARE(c.value("sides").toList().value(1).toMap().value("line").toString(), QString("Line 55"));
        QCOMPARE(c.value("words").toString(),
                 QString("Another agent, \"Retry the upload\" (branch agent/s1, pull request https://github.com/o/r/pull/7), also changes "
                         "src/client.rs, lines 40 to 62. Keep your change of this file clear of those lines, or tell me how the two fit together."));
        QCOMPARE(c.value("action").toString(), QString("tell"));
        edit(env, "lines", "apart");
        QTRY_COMPARE(card(env.controller).value("verdict").toString(), QString("Different places of the file: git can merge them."));
        QCOMPARE(env.controller.collisions()->cardsFor("s3").size(), 1);
        QCOMPARE(env.controller.collisions()->cardsFor("s2").size(), 0);
    }

    void anOlderListDoesNotBringAQuietCardBack()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCollisions(); });
        QVERIFY(env.connected());
        CollisionsController *c = env.controller.collisions();
        QTRY_COMPARE(c->cards().size(), 1);
        const QJsonArray before = env.daemon.collisions;
        env.daemon.collisionsDeferred = true;
        env.server.pushEvent({{"type", "collisions_changed"}, {"data", QJsonObject{}}});
        QTRY_COMPARE(env.server.countOf("collisions.list"), 2);
        c->quiet("c1", "pair");
        QTRY_COMPARE(c->cardsFor("s3").size(), 0);
        QVERIFY(env.server.release("collisions.list", FakeReply::ok(before)));
        QTest::qWait(100);
        QCOMPARE(c->cardsFor("s3").size(), 0);
        QCOMPARE(card(env.controller).value("verdict").toString(), QString("You said this is fine."));
    }

    void editedWordsNeverGoToAnotherAgentThanTheOneTheyWereWrittenFor()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCollisions(); });
        QVERIFY(env.connected());
        StubTerminals terminals;
        env.controller.question()->setTerminals(&terminals);
        QTRY_COMPARE(env.controller.collisions()->cards().size(), 1);
        TellController *t = env.controller.tell();
        const QString old = card(env.controller).value("key").toString();
        t->setText(old, "Wait for the merge.", card(env.controller).value("words").toString());
        edit(env, "second", "s1");
        QTRY_COMPARE(card(env.controller).value("second").toString(), QString("s1"));
        const QString key = card(env.controller).value("key").toString();
        QVERIFY(key != old);
        QVERIFY(t->text(key, card(env.controller).value("words").toString()).contains("Jenkins agent image"));
        // The card goes: what was typed stays.
        env.daemon.collisions = {};
        env.server.pushEvent({{"type", "collisions_changed"}, {"data", QJsonObject{}}});
        QTRY_COMPARE(env.controller.collisions()->cards().size(), 0);
        QCOMPARE(t->unsent("s3"), QStringList{old});
        t->send("s3", old);
        QTRY_COMPARE(env.daemon.tells.size(), 1);
        QCOMPARE(env.daemon.tells[0].value("id").toString(), QString("s3"));
        QCOMPARE(env.daemon.tells[0].value("text").toString(), QString("Wait for the merge."));
        env.controller.question()->setTerminals(nullptr);
    }

    // The cards can be read before the agents are: what a card offers follows the agents when they arrive.
    void theCardOffersTellingOnceItsAgentsAreRead()
    {
        std::optional<Session> known;
        CollisionsController c(
            [](const QString &method, const QJsonObject &, std::function<void(const RpcResult &)> done) {
                const QJsonArray cards{QJsonObject{{"id", "c1"}, {"path", "a.rs"}, {"lines", "collide"}, {"second", "s3"}, {"sides", QJsonArray{}}}};
                RpcResult r;
                r.ok = true;
                r.result = method == QLatin1String("collisions.list") ? QJsonValue(cards) : QJsonValue(QJsonArray{});
                done(r);
            },
            [&known](const QString &) { return known; });
        c.setSupported(true);
        QCOMPARE(c.cards().value(0).toMap().value("action").toString(), QString());
        const int before = c.revision();
        known = Session{};
        known->state = SessionState::Running;
        c.sessionsRead();
        QVERIFY(c.revision() > before);
        QCOMPARE(c.cards().value(0).toMap().value("action").toString(), QString("tell"));
    }

    void anOlderCoreShowsNothing()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCollisions(); d.capabilities.removeAll("collisions"); });
        QVERIFY(env.connected());
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("collisions.list"), 0);
        QVERIFY(!env.controller.collisions()->supported());
    }
};

QTEST_MAIN(TstCollisions)
#include "tst_collisions.moc"
