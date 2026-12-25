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
        const auto pieces = e.line->piecesOf("s-retry");
        QCOMPARE(pieces.last().toMap().value("kind").toString(), QString("your_turn"));
        QVERIFY(pieces.last().toMap().value("tip").toString().contains("your turn: it finished"));
        QCOMPARE(e.lane("s-retry").value("under").toString(), QString("api"));
        bool several = false;
        for (const QVariant &m : e.line->marksOf("s-retry"))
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
        QCOMPARE(e.line->piecesOf("s-retry").size(), 1); // the one that ends before it begins is left out
        QVERIFY(e.line->piecesOf("s-retry").first().toMap().value("tip").toString().contains("dreaming"));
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

    // Pieces are kept in absolute time: a later reading of the same states changes no lane.
    void unchangedLanesAreNotRebuilt()
    {
        Env e;
        e.line->setEvery(1000000);
        QDateTime now = QDateTime::fromString("2026-12-24T08:00:00Z", Qt::ISODate);
        e.line->setClock([&now] { return now; });
        e.show();
        QSignalSpy redrawn(e.line->lanes(), &QAbstractItemModel::dataChanged);
        QSignalSpy axis(e.line, &TimelineController::changed);
        now = now.addSecs(30);
        QJsonObject later = e.env.daemon.timeline;
        later.insert("from", "2026-12-23T08:00:30Z");
        later.insert("to", "2026-12-24T08:00:30Z");
        e.env.daemon.timeline = later;
        e.line->setSupported(true);
        QTRY_VERIFY(axis.size() >= 2);
        QCOMPARE(redrawn.size(), 0);
    }

    void aRestingPointerHoldsOnlyAFewSeconds()
    {
        Env e;
        e.line->setEvery(20);
        e.line->setHold(100);
        e.show();
        e.line->hold(true);
        e.env.daemon.timeline.insert("lanes", QJsonArray{});
        QTest::qWait(50);
        QCOMPARE(e.line->lanes()->rowCount(), 2);
        QTRY_COMPARE(e.line->lanes()->rowCount(), 0); // the pointer did not leave
    }

    void aSlowAnswerIsShownWhenNothingNewerCame()
    {
        Env e;
        e.line->setEvery(30);
        e.env.daemon.timelineDeferred = true;
        e.env.controller.selectAgent("");
        e.env.controller.setSection("timeline");
        QTRY_VERIFY(e.env.server.countOf("timeline.get") >= 3); // newer ones are on their way
        e.env.server.release("timeline.get", FakeReply::ok(e.env.daemon.timeline));
        QTRY_COMPARE(e.line->lanes()->rowCount(), 2);
    }

    void turnedTextIsSpelledOut()
    {
        Env e;
        QJsonArray lanes = e.env.daemon.timeline.value("lanes").toArray();
        QJsonObject lane = lanes.at(0).toObject();
        lane.insert("name", QString::fromUtf8("a\u202Eb"));
        lanes.replace(0, lane);
        e.env.daemon.timeline.insert("lanes", lanes);
        e.show();
        QCOMPARE(e.lane("s-retry").value("name").toString(), QString("a\\u{202e}b"));
        QVERIFY(!e.line->sentence().contains(QChar(0x202E)));
    }

    void thePlaceUnderThePointerIsFoundFromItsTime()
    {
        Env e;
        e.show();
        const auto pieces = e.line->piecesOf("s-retry");
        const QVariantMap last = pieces.last().toMap();
        const double mid = last.value("x").toDouble() + last.value("width").toDouble() / 2;
        const QVariantMap hit = e.line->at("s-retry", mid, 0.4, 0.001);
        QCOMPARE(hit.value("index"), last.value("index"));
        QCOMPARE(hit.value("tip"), last.value("tip"));
        QVERIFY(e.line->at("s-retry", -1, 0.4, 0.001).value("tip").toString().isEmpty());
    }

    // Core names the long times with nothing to show; each is a narrow break, and the rest gets their room.
    void aBreakIsNarrowAndTheTimesBesideItStayRight()
    {
        Env e;
        e.env.daemon.timeline.insert("gaps", QJsonArray{});
        e.env.daemon.timeline.insert("breaks", QJsonArray{QJsonObject{{"from", "2026-12-23T20:00:00Z"}, {"to", "2026-12-24T06:00:00Z"}}});
        e.line->setWidth(1000);
        e.show();
        QVERIFY(e.env.server.requests().last().second.value("fit").toBool());
        // 14 hours share 964 pixels, and the 10 of the break have 36.
        const auto near = [](double a, double b) { return qAbs(a - b) < 0.002; };
        const QVariantMap first = e.line->piecesOf("s-retry").first().toMap(); // from 12:00
        QVERIFY2(near(first.value("x").toDouble(), 4 * 0.964 / 14), qPrintable(first.value("x").toString()));
        const double middle = 12 * 0.964 / 14 + 0.018;
        QVERIFY(e.line->at("s-retry", middle, 0.5, 0.001).value("tip").toString().startsWith("Nothing to show"));
        QStringList labels;
        for (const QVariant &tick : e.line->axis().value("ticks").toList()) labels << tick.toMap().value("text").toString();
        QVERIFY2(labels.contains("10 h not shown"), qPrintable(labels.join(' ')));
        // A drag to the right of it chooses the time that is drawn there.
        e.line->zoom(middle + 0.018, 1);
        QTRY_COMPARE(e.env.server.requests().last().second.value("from").toString().left(16), QString("2026-12-24T06:00"));
    }

    void theAxisHasRoundTimesThatNeverOverlap()
    {
        Env e;
        e.env.daemon.timeline.insert("from", "2026-12-23T08:07:12Z");
        e.env.daemon.timeline.insert("to", "2026-12-24T08:07:12Z");
        e.show();
        for (const int width : {300, 460, 960, 1600}) {
            e.line->setWidth(width);
            double end = -1;
            int times = 0;
            for (const QVariant &value : e.line->axis().value("ticks").toList()) {
                const QVariantMap tick = value.toMap();
                const QString text = tick.value("text").toString();
                const double wide = 7.0 * text.size(), left = qBound(0.0, tick.value("x").toDouble() * width - wide / 2, width - wide);
                QVERIFY2(left > end, qPrintable(QString("%1 at %2 of %3").arg(text).arg(left).arg(width)));
                end = left + wide;
                if (text == "now") continue;
                QVERIFY2(text.endsWith(":00"), qPrintable(text));
                ++times;
            }
            QVERIFY2(times >= 2, qPrintable(QString::number(width)));
        }
    }

    // A width that is known only after the first reading, or another one, is read for.
    void anotherWidthIsReadFor()
    {
        Env e;
        e.line->setWidth(1000);
        e.show();
        const int asked = e.env.server.countOf("timeline.get");
        e.line->setWidth(1010);
        QTest::qWait(400);
        QCOMPARE(e.env.server.countOf("timeline.get"), asked);
        e.line->setWidth(500);
        QTRY_COMPARE(e.env.server.countOf("timeline.get"), asked + 1);
        QCOMPARE(e.env.server.requests().last().second.value("resolution_seconds").toInt(), 172);
    }

    void agentsWithNextToNothingAreOneLineThatOpens()
    {
        Env e;
        QJsonArray lanes = e.env.daemon.timeline.value("lanes").toArray();
        for (int i = 0; i < 3; ++i)
            lanes << QJsonObject{{"session_id", QString("x%1").arg(i)}, {"name", QString("try %1").arg(i)}, {"project", "api"}, {"removed", true}, {"short", true},
                                 {"pieces", QJsonArray{QJsonObject{{"from", QString("2026-12-24T07:0%1:00Z").arg(i)}, {"to", QString("2026-12-24T07:0%1:20Z").arg(i)}, {"kind", "worked"}}}},
                                 {"marks", QJsonArray{}}, {"worked_seconds", 20}, {"waited_seconds", 0}, {"your_turn_seconds", 0}};
        e.env.daemon.timeline.insert("lanes", lanes);
        e.show();
        QCOMPARE(e.line->lanes()->rowCount(), 3);
        QCOMPARE(e.line->lanes()->at(2).value("name").toString(), QString("3 short agents"));
        const QString key = e.line->lanes()->at(2).value("session").toString();
        QCOMPARE(e.line->piecesOf(key).size(), 3);
        QVERIFY(e.line->piecesOf(key).at(1).toMap().value("tip").toString().startsWith("try 1"));
        QMetaObject::invokeMethod(e.line, "toggleShort");
        QCOMPARE(e.line->lanes()->rowCount(), 6);
        QCOMPARE(e.lane("x0").value("name").toString(), QString("try 0"));
        QMetaObject::invokeMethod(e.line, "toggleShort");
        QCOMPARE(e.line->lanes()->rowCount(), 3);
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
