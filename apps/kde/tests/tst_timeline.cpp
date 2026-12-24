// The timeline (spec 0.1.19): when did agents wait for the owner, and for how long.
#include <QSignalSpy>

#include "coreenv.h"
#include "models/timeline.h"

using namespace sy;

class TstTimeline : public QObject {
    Q_OBJECT
    struct Env {
        CoreEnv env;
        TimelineController *line;
        explicit Env() : env([](FakeDaemon &d) { d.seedTimeline(); }), line(env.controller.timeline())
        {
            QVERIFY(env.connected());
            line->setClock([] { return QDateTime::fromString("2026-12-24T08:00:00Z", Qt::ISODate); });
        }
        void show()
        {
            env.controller.selectAgent("");
            env.controller.setSection("timeline");
            QTRY_VERIFY(line->loaded());
        }
        QVariantMap lane(const QString &id) const { return line->lanes()->at(line->lanes()->rowOf(id)); }
    };

private slots:
    void itSaysWhoWaitedAndHowLong()
    {
        Env e;
        e.show();
        QCOMPARE(e.line->lanes()->rowCount(), 2);
        QCOMPARE(e.lane("s-retry").value("name").toString(), QString("retry-api"));
        QCOMPARE(e.lane("s-retry").value("waited").toString(), QString("waited for you 48 min"));
        QCOMPARE(e.lane("s-retry").value("worked").toString(), QString("worked 2 h 12 min"));
        QVERIFY(e.line->sentence().startsWith("Agents waited for you "));
        QVERIFY(e.line->sentence().contains("(retry-api, "));
        // Its turn is apart from a question, and no part of the headline.
        QCOMPARE(e.lane("s-retry").value("yours").toString(), QString("your turn 40 min"));
        const auto pieces = e.lane("s-retry").value("pieces").toList();
        QCOMPARE(pieces.last().toMap().value("kind").toString(), QString("your_turn"));
        QVERIFY(pieces.last().toMap().value("tip").toString().contains("your turn: it finished"));
        QCOMPARE(e.lane("s-retry").value("under").toString(), QString("api"));
        bool several = false;
        for (const QVariant &m : e.lane("s-retry").value("marks").toList())
            several = several || m.toMap().value("tip").toString().contains("Find the callers (3 in all)");
        QVERIFY(several);
        QVERIFY(e.lane("s-gone").value("removed").toBool());
        QCOMPARE(e.line->axis().value("gaps").toList().size(), 1);
        QVERIFY(e.line->notes().join(' ').contains("3 more agents"));
        e.line->setOnlyWaited(true);
        QCOMPARE(e.line->lanes()->rowCount(), 1);
    }

    // The headline is the time in which anyone waited; the sum over the agents is only in its tooltip.
    void theAddedTimeIsOnlyInTheTooltip()
    {
        Env e;
        QJsonObject waited = e.env.daemon.timeline.value("waited").toObject();
        waited.insert("seconds", 2880);
        waited.insert("added_seconds", 7200);
        e.env.daemon.timeline.insert("waited", waited);
        e.show();
        QVERIFY(e.line->sentence().startsWith("Agents waited for you 48 min in this span"));
        QVERIFY(!e.line->sentence().contains("2 h"));
        QCOMPARE(e.line->sentenceTip(), QString("Added up over the agents: 2 h 0 min"));
    }

    void kindsAndMarksThisAppDoesNotKnowBreakNothing()
    {
        Env e;
        QJsonArray lanes = e.env.daemon.timeline.value("lanes").toArray();
        QJsonObject lane = lanes.at(0).toObject();
        lane.insert("pieces", QJsonArray{QJsonObject{{"from", "2026-12-24T01:00:00Z"}, {"to", "2026-12-24T02:00:00Z"}, {"kind", "dreaming"}},
                                         QJsonObject{{"from", "2026-12-24T03:00:00Z"}, {"to", "2026-12-24T02:00:00Z"}, {"kind", "worked"}}});
        lane.insert("marks", QJsonArray{QJsonObject{{"at", "2026-12-24T01:30:00Z"}, {"kind", "sang"}}});
        lanes.replace(0, lane);
        e.env.daemon.timeline.insert("lanes", lanes);
        e.show();
        QCOMPARE(e.lane("s-retry").value("pieces").toList().size(), 1); // the one that ends before it begins is left out
        QVERIFY(e.lane("s-retry").value("pieces").toList().first().toMap().value("tip").toString().contains("dreaming"));
    }

    void itIsReadOnlyOnScreenAndNothingMovesUnderThePointer()
    {
        Env e;
        e.line->setEvery(20);
        QTest::qWait(100);
        QCOMPARE(e.env.server.countOf("timeline.get"), 0);
        e.show();
        e.env.controller.setWindowShown(false);
        QTest::qWait(50);
        const int asked = e.env.server.countOf("timeline.get");
        QTest::qWait(100);
        QCOMPARE(e.env.server.countOf("timeline.get"), asked);
        e.env.controller.setWindowShown(true);
        e.line->hold(true);
        e.env.daemon.timeline.insert("lanes", QJsonArray{});
        QTRY_VERIFY(e.env.server.countOf("timeline.get") > asked + 2);
        QCOMPARE(e.line->lanes()->rowCount(), 2);
        e.line->hold(false);
        QCOMPARE(e.line->lanes()->rowCount(), 0);
    }

    void anAnswerForAnotherSpanIsDropped()
    {
        Env e;
        e.env.daemon.timelineDeferred = true;
        e.env.controller.selectAgent("");
        e.env.controller.setSection("timeline");
        QTRY_COMPARE(e.env.server.countOf("timeline.get"), 1);
        e.env.daemon.timelineDeferred = false;
        e.line->setSpan("7d");
        QTRY_VERIFY(e.line->loaded());
        e.env.server.release("timeline.get", FakeReply::ok(QJsonObject{{"lanes", QJsonArray{}}}));
        QTest::qWait(100);
        QCOMPARE(e.line->lanes()->rowCount(), 2);
        const auto p = e.env.server.requests().last().second;
        QCOMPARE(p.value("from").toString(), QString("2026-12-17T08:00:00Z"));
        QVERIFY(p.value("resolution_seconds").toInt() > 60);
    }

    void aDraggedSpanAndAClickedPiece()
    {
        Env e;
        e.show();
        e.line->zoom(0.5, 0.25);
        QCOMPARE(e.line->span(), QString("custom"));
        QTRY_COMPARE(e.env.server.requests().last().second.value("from").toString(), QString("2026-12-23T14:00:00Z"));
        QCOMPARE(e.env.server.requests().last().second.value("to").toString(), QString("2026-12-23T20:00:00Z"));
        e.line->setSpan("24h");
        QTRY_COMPARE(e.line->lanes()->rowCount(), 2);
        e.line->pick("s-retry", 1);
        QVERIFY(e.line->picked().value("text").toString().contains("waited for you: it asked in its terminal"));
        e.line->unpick();
        QVERIFY(e.line->picked().isEmpty());
    }
};

QTEST_MAIN(TstTimeline)
#include "tst_timeline.moc"
