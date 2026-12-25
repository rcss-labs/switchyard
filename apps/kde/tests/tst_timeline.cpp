// The timeline (spec 0.1.19): when did agents wait for the owner, and for how long.
#include <QSignalSpy>

#include "coreenv.h"
#include "models/timeline.h"

#include <QRegularExpression>
#include <array>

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
        /// One agent with these pieces, as "24T08:00" of December, and these breaks.
        void give(const QString &from, const QString &to, const QList<std::array<QString, 3>> &pieces, const QList<std::array<QString, 2>> &breaks = {}, bool fit = true)
        {
            QJsonArray all, folded;
            for (const auto &p : pieces) all << QJsonObject{{"from", "2026-12-" + p[0] + ":00Z"}, {"to", "2026-12-" + p[1] + ":00Z"}, {"kind", p[2]}};
            for (const auto &b : breaks) folded << QJsonObject{{"from", "2026-12-" + b[0] + ":00Z"}, {"to", "2026-12-" + b[1] + ":00Z"}};
            env.daemon.timeline = QJsonObject{{"from", "2026-12-" + from + ":00Z"}, {"to", "2026-12-" + to + ":00Z"}, {"breaks", folded}, {"fit", fit}, {"gaps", QJsonArray{}}, {"at_once", QJsonArray{}},
                                              {"lanes", QJsonArray{QJsonObject{{"session_id", "one"}, {"name", "one"}, {"pieces", all}, {"marks", QJsonArray{}}, {"worked_seconds", 60}, {"waited_seconds", 0}, {"your_turn_seconds", 0}}}},
                                              {"waited", QJsonObject{{"seconds", 0}, {"added_seconds", 0}}}};
        }
        QStringList labels() const
        {
            QStringList out;
            for (const QVariant &tick : line->axis().value("ticks").toList()) out << tick.toMap().value("text").toString();
            return out;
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
        QCOMPARE(e.lane("s-retry").value("line").toString(), QString("waited for you 48 min"));
        QCOMPARE(e.lane("s-retry").value("spoken").toString(), QString("retry-api: waited for you 48 min, worked 2 h 12 min, finished and idle 40 min"));
        QCOMPARE(e.lane("s-gone").value("line").toString(), QString("did not wait"));
        QVERIFY(e.lane("s-gone").value("removed").toBool());
        QCOMPARE(e.line->sentence(), QString("Agents waited for you 48 min"));
        QVERIFY2(e.line->longest().startsWith("Longest: 48 min (retry-api, "), qPrintable(e.line->longest()));
        QVERIFY(e.line->note().contains("3 less busy agents"));
        QVERIFY(!e.line->note().contains("Nothing recorded")); // it was recorded all the time
        // The legend has what is in the picture: nothing was drawn as ended, and nothing is called mixed.
        QCOMPARE(e.line->axis().value("kinds").toStringList(), QStringList({"worked", "waited", "your_turn", "failed", "limit", "review"}));
    }

    void whenNobodyWaitedAndNothingWasRecordedItSaysSo()
    {
        Env e;
        e.env.daemon.timeline.insert("waited", QJsonObject{{"seconds", 0}, {"added_seconds", 0}});
        e.env.daemon.timeline.insert("states_since", "2026-12-23T12:00:00Z");
        e.show();
        QCOMPARE(e.line->sentence(), QString("No agent waited for you."));
        QVERIFY(e.line->longest().isEmpty());
        QVERIFY(e.line->note().startsWith("Nothing recorded before 23 Dec "));
    }

    void aKindThisAppDoesNotKnowBreaksNothing()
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
        const auto bar = e.line->barOf("s-retry");
        QCOMPARE(bar.size(), 1); // the one that ends before it begins is left out
        const QString tip = e.line->at("s-retry", bar.first().toMap().value("x").toDouble() + 0.01);
        QVERIFY2(tip.contains("dreaming") && tip.contains("sang"), qPrintable(tip));
    }

    // What is too narrow to be read is part of what is beside it, but a wait never is.
    void narrowPiecesAreJoinedAndWaitsStay()
    {
        const TimeAxis axis(1000, 2000, {}, 0); // a pixel is a second
        const auto bar = [&](const QList<LanePiece> &pieces) {
            QStringList out;
            for (const LanePiece &p : barOf(pieces, axis, 1000)) out << QString("%1 %2-%3").arg(p.kind).arg(p.from).arg(p.to);
            return out.join(", ");
        };
        const QString work = "worked", wait = "waited", idle = "your_turn";
        QCOMPARE(bar({{1000, 1100, work}, {1100, 1106, idle}, {1106, 1200, work}}), QString("worked 1000-1200"));
        QCOMPARE(bar({{1000, 1100, work}, {1100, 1108, idle}, {1108, 1200, work}}), QString("worked 1000-1100, your_turn 1100-1108, worked 1108-1200"));
        QCOMPARE(bar({{1000, 1100, work}, {1100, 1101, wait}, {1101, 1200, work}}), QString("worked 1000-1100, waited 1100-1101, worked 1101-1200"));
        QCOMPARE(bar({{1000, 1050, wait}, {1050, 1059, work}, {1059, 1070, wait}}), QString("waited 1000-1070"));
        QCOMPARE(bar({{1000, 1050, wait}, {1050, 1060, work}, {1060, 1070, wait}}), QString("waited 1000-1050, worked 1050-1060, waited 1060-1070"));
        QCOMPARE(bar({{1000, 1050, wait}, {1050, 1053, idle}, {1053, 1100, work}}), QString("waited 1000-1050, worked 1050-1100"));
        QCOMPARE(bar({{1000, 1050, work}, {1080, 1100, work}}), QString("worked 1000-1050, worked 1080-1100")); // not recorded between them
    }

    // A chain of short waits is not one long wait: what is joined was mostly waited for.
    void aJoinedWaitTakesInNoMoreThanWasWaited()
    {
        const auto waits = [](const QList<LanePiece> &pieces, const TimeAxis &axis) {
            QList<LanePiece> out = barOf(pieces, axis, 1000);
            out.removeIf([](const LanePiece &p) { return p.kind != "waited"; });
            return out;
        };
        const auto chain = [](int count, double every, double length) {
            QList<LanePiece> out;
            for (int i = 0; i < count; ++i) {
                out << LanePiece{i * every, i * every + length, "waited"};
                out << LanePiece{i * every + length, (i + 1) * every, "worked"};
            }
            return out;
        };
        const TimeAxis seconds(0, 1000, {}, 0), hours(0, 1000 * 3600, {}, 0); // that a pixel is
        const auto one = waits(chain(3, 7, 5), seconds);
        QCOMPARE(one.size(), 1);
        QCOMPARE(one.first().to, 19.0);
        QCOMPARE(one.first().waits, 3);
        QCOMPARE(one.first().waited, 15.0);
        QCOMPARE(waits(chain(20, 8, 1), seconds).size(), 20);
        // 5 minutes asked every 3 hours, 40 times: each joined one is no wider than any wait is drawn.
        const auto many = waits(chain(40, 3 * 3600, 300), hours);
        QVERIFY2(many.size() >= 13, qPrintable(QString::number(many.size())));
        for (const LanePiece &p : many) QVERIFY2(p.to - p.from <= 6 * 3600 + 1, qPrintable(QString::number(p.to - p.from)));
        // A failure between two waits is not hidden.
        QCOMPARE(waits({{0, 50, "waited"}, {50, 58, "failed"}, {58, 100, "waited"}}, seconds).size(), 2);
        // What Core has fitted is drawn as it came.
        TimeAxis fitted = seconds;
        fitted.fitted = true;
        const QList<LanePiece> given = chain(3, 7, 5);
        QCOMPARE(barOf(given, fitted, 1000), given);
    }

    void aWaitThatCoreJoinedSaysHowManyItIs()
    {
        Env e;
        e.line->setWidth(1000);
        e.give("24T00:00", "24T08:00", {{"24T00:00", "24T04:00", "worked"}, {"24T04:00", "24T04:19", "waited"}, {"24T04:19", "24T04:20", "worked"}, {"24T04:20", "24T04:40", "waited"}, {"24T04:40", "24T08:00", "worked"}});
        QJsonArray lanes = e.env.daemon.timeline.value("lanes").toArray();
        QJsonObject lane = lanes.at(0).toObject();
        QJsonArray pieces = lane.value("pieces").toArray();
        QJsonObject joined = pieces.at(1).toObject();
        joined.insert("reason", "question");
        joined.insert("waits", 3);
        joined.insert("waited_seconds", 900);
        pieces.replace(1, joined);
        lane.insert("pieces", pieces);
        lanes.replace(0, lane);
        e.env.daemon.timeline.insert("lanes", lanes);
        e.show();
        const auto bar = e.line->barOf("one");
        QCOMPARE(bar.size(), 5); // none is joined again
        const QString tip = e.line->at("one", bar.at(1).toMap().value("x").toDouble() + 0.005);
        QVERIFY2(tip.endsWith(": 3 waits, 15 min in all"), qPrintable(tip));
    }

    // Beside "now" the length of a break moves aside, and "now" goes when there is no room for both.
    void theLengthOfABreakIsAlwaysWritten()
    {
        Env e;
        e.give("23T08:00", "24T08:00", {{"23T08:00", "23T12:00", "worked"}, {"23T12:00", "24T08:00", "your_turn"}}, {{"23T12:05", "24T07:55"}});
        e.line->setWidth(1000);
        e.show();
        QVERIFY2(e.labels().contains("20 h") && e.labels().contains("now"), qPrintable(e.labels().join(", ")));
        for (const int width : {60, 120, 300, 700, 1600}) {
            e.line->setWidth(width);
            QVERIFY2(e.labels().contains("20 h"), qPrintable(QString("%1: %2").arg(width).arg(e.labels().join(", "))));
        }
    }

    void eachStretchBetweenBreaksBeginsWithItsDate()
    {
        Env e;
        // Work on two afternoons of a week.
        e.give("17T12:00", "24T08:00", {{"17T12:10", "17T16:00", "worked"}, {"17T16:00", "20T13:00", "your_turn"}, {"20T13:00", "20T17:00", "worked"}, {"20T17:00", "24T08:00", "your_turn"}},
               {{"17T16:10", "20T12:50"}, {"20T17:10", "24T07:50"}});
        e.line->setSpan("7d");
        for (const int width : {500, 1000, 1600}) {
            e.line->setWidth(width);
            e.show();
            const QStringList labels = e.labels();
            const QString all = QString("%1: %2").arg(width).arg(labels.join(", "));
            QCOMPARE(labels.filter(QRegularExpression("^\\d+ h$|^\\d+ d$")).size(), 2);
            QVERIFY2(labels.filter("17 Dec ").size() == 1 && labels.filter("20 Dec ").size() == 1, qPrintable(all));
            QVERIFY2(labels.filter(QRegularExpression("^\\d\\d:\\d\\d$")).size() >= (width < 1000 ? 0 : 2), qPrintable(all));
        }
    }

    // A piece that goes on through a break has its middle in it, and still tells what it is.
    void theKeyboardReachesAPieceAcrossABreak()
    {
        Env e;
        e.give("23T08:00", "24T08:00", {{"23T08:00", "23T10:00", "worked"}, {"23T10:00", "24T07:00", "your_turn"}, {"24T07:00", "24T08:00", "worked"}}, {{"23T10:10", "24T06:50"}});
        e.line->setWidth(1000);
        e.show();
        const auto text = [&] { return e.line->picked().value("text").toString(); };
        e.line->step("one", 1);
        const QString first = text();
        e.line->step("one", 1);
        QVERIFY2(text().contains("(21 h)") || text().contains("(21 h 0 min)"), qPrintable(text()));
        QVERIFY2(!text().contains("Nothing happened"), qPrintable(text()));
        e.line->step("one", 1);
        QVERIFY2(text().contains("): worked") && text() != first, qPrintable(text()));
        e.line->step("one", -1);
        e.line->step("one", -1);
        QCOMPARE(text(), first);
        // The band says how long it is, also where no bar is.
        const QVariantMap band = e.line->axis().value("breaks").toList().first().toMap();
        const double x = band.value("x").toDouble() + band.value("width").toDouble() / 2;
        QCOMPARE(e.line->at("one", x), QString("Nothing happened for 21 h"));
        QCOMPARE(e.line->at("", x), QString("Nothing happened for 21 h"));
        QVERIFY(e.line->at("", 0.01).isEmpty());
    }

    void anAgentInsideABreakTellsItself()
    {
        Env e;
        e.give("23T08:00", "24T08:00", {{"23T20:00", "23T20:01", "failed"}}, {{"23T10:10", "24T06:50"}});
        QJsonArray lanes = e.env.daemon.timeline.value("lanes").toArray();
        QJsonObject brief = lanes.at(0).toObject(), other = brief;
        brief.insert("removed", true);
        brief.insert("short", true);
        other.insert("session_id", "two");
        other.insert("pieces", QJsonArray{QJsonObject{{"from", "2026-12-23T08:00:00Z"}, {"to", "2026-12-23T10:00:00Z"}, {"kind", "worked"}}});
        e.env.daemon.timeline.insert("lanes", QJsonArray{brief, other});
        e.line->setWidth(1000);
        e.show();
        e.line->toggleShort();
        const QVariantMap bar = e.line->barOf("one").first().toMap();
        QVERIFY2(e.line->at("one", bar.value("x").toDouble() + 0.002).contains("): failed"), qPrintable(e.line->at("one", bar.value("x").toDouble() + 0.002)));
    }

    // What Core has to say of its answer is told: without it an old wait looks finished.
    void theNotesOfCoreAreShown()
    {
        Env e;
        const QString asked = "Before 23 December 2026, 12:00 Switchyard did not record whether an agent asked or had finished.", clock = "1 piece was left out: the clock of this computer was set back.";
        e.env.daemon.timeline.insert("states_since", "2026-12-23T12:00:00Z");
        e.env.daemon.timeline.insert("notes", QJsonArray{asked, clock});
        e.show();
        QVERIFY2(e.line->note().startsWith("Nothing recorded before 23 Dec "), qPrintable(e.line->note()));
        QVERIFY2(e.line->note().endsWith(' ' + asked + ' ' + clock), qPrintable(e.line->note()));
    }

    // It finished before the first thing that happened, where Core begins the axis.
    void anAgentBeforeTheAxisSaysWhenItWas()
    {
        Env e;
        e.give("24T04:00", "24T08:00", {{"24T01:00", "24T03:00", "your_turn"}});
        QJsonArray lanes = e.env.daemon.timeline.value("lanes").toArray();
        QJsonObject other = lanes.at(0).toObject();
        other.insert("session_id", "two");
        other.insert("pieces", QJsonArray{QJsonObject{{"from", "2026-12-24T04:10:00Z"}, {"to", "2026-12-24T06:00:00Z"}, {"kind", "worked"}}});
        lanes << other;
        e.env.daemon.timeline.insert("lanes", lanes);
        e.show();
        QCOMPARE(e.line->lanes()->rowCount(), 2);
        QVERIFY(e.line->barOf("one").isEmpty());
        QVERIFY2(e.lane("one").value("line").toString().startsWith("24 Dec "), qPrintable(e.lane("one").value("line").toString()));
        QCOMPARE(e.lane("two").value("line").toString(), QString("did not wait"));
        QVERIFY(e.line->shortWords().isEmpty());
    }

    // Core says which agents are short; one that the span cuts is not, however little of it is there.
    void aRemovedAgentThatTheSpanCutsIsNotShort()
    {
        for (const bool fit : {true, false}) {
            Env e;
            e.give("24T04:00", "24T08:00", {{"24T04:00", "24T04:00", "worked"}}, {}, fit);
            QJsonArray lanes = e.env.daemon.timeline.value("lanes").toArray();
            QJsonObject lane = lanes.at(0).toObject();
            lane.insert("removed", true);
            lane.insert("pieces", QJsonArray{QJsonObject{{"from", "2026-12-24T04:00:00Z"}, {"to", "2026-12-24T04:00:20Z"}, {"kind", "worked"}}});
            e.env.daemon.timeline.insert("lanes", QJsonArray{lane});
            e.show();
            QVERIFY2(e.line->shortWords().isEmpty(), fit ? "fitted" : "older Core");
            QCOMPARE(e.line->lanes()->rowCount(), 1);
        }
    }

    void anEndedTimeInsideABarHasNoWords()
    {
        Env e;
        e.give("24T00:00", "24T08:00", {{"24T00:00", "24T02:00", "ended"}, {"24T02:00", "24T04:00", "worked"}, {"24T04:00", "24T06:00", "ended"}, {"24T06:00", "24T08:00", "worked"}});
        e.show();
        const auto bar = e.line->barOf("one");
        QCOMPARE(bar.size(), 2);
        const QVariantMap first = bar.first().toMap(), last = bar.last().toMap();
        QVERIFY(e.line->at("one", (first.value("x").toDouble() + first.value("width").toDouble() + last.value("x").toDouble()) / 2).isEmpty());
    }

    void aFailedReadingMovesNothingUnderThePointer()
    {
        Env e;
        e.line->setEvery(20);
        e.show();
        e.line->hold(true);
        e.env.server.setHandler("timeline.get", [](const QJsonObject &) { return FakeReply::error(-32000, "the disk is full"); });
        const int asked = e.env.server.countOf("timeline.get");
        QTRY_VERIFY(e.env.server.countOf("timeline.get") > asked + 3);
        QVERIFY(e.line->problem().isEmpty());
        e.line->hold(false);
        QCOMPARE(e.line->problem(), QString("the disk is full"));
        QCOMPARE(e.line->lanes()->rowCount(), 2);
    }

    void aDragOverTheAxisHoldsThePictureUntilItEnds()
    {
        Env e;
        e.line->setEvery(20);
        e.line->setHold(50);
        e.show();
        e.line->drag(true);
        e.line->hold(true); // the pointer passes over the lanes
        e.line->hold(false);
        e.env.daemon.timeline.insert("lanes", QJsonArray{});
        QTest::qWait(200);
        QCOMPARE(e.line->lanes()->rowCount(), 2);
        e.line->drag(false);
        QCOMPARE(e.line->lanes()->rowCount(), 0);
    }

    void aPlaceOnTheBarTellsWhatHappenedThere()
    {
        Env e;
        e.show();
        const auto bar = e.line->barOf("s-retry");
        const auto middle = [&](int i) { const QVariantMap p = bar.at(i).toMap(); return p.value("x").toDouble() + p.value("width").toDouble() / 2; };
        const QString waited = e.line->at("s-retry", middle(1));
        QVERIFY2(waited.contains(" (48 min): waited for you: it asked in its terminal\n"), qPrintable(waited));
        QVERIFY(waited.contains("asked: Allow terraform fmt?"));
        QVERIFY(e.line->at("s-retry", middle(0)).contains("Step: Retry the upstream call"));
        QVERIFY(!e.line->at("s-retry", middle(0)).contains("Find the callers")); // subagents are not told
        const int review = int(std::find_if(bar.begin(), bar.end(), [](const QVariant &p) { return p.toMap().value("kind") == "review"; }) - bar.begin());
        QVERIFY(e.line->at("s-retry", middle(review)).contains("checks failed: #41"));
        QVERIFY(e.line->at("s-retry", 1).isEmpty()); // beside the bar
        // What is kept, and the way to the next piece by the keyboard.
        e.line->pick("s-retry", middle(1));
        QCOMPARE(e.line->picked().value("text").toString(), waited);
        e.line->step("s-retry", 1);
        QVERIFY2(e.line->picked().value("text").toString().contains("): worked"), qPrintable(e.line->picked().value("text").toString()));
        e.line->step("s-retry", -1);
        QCOMPARE(e.line->picked().value("text").toString(), waited);
        e.line->unpick();
        QVERIFY(e.line->picked().isEmpty());
    }

    void thoseThatAreThereComeFirstAndTheBusiestOfThem()
    {
        Env e;
        QJsonArray lanes;
        const auto lane = [&](const QString &id, bool removed, int hours) {
            lanes << QJsonObject{{"session_id", id}, {"name", id}, {"removed", removed}, {"marks", QJsonArray{}}, {"worked_seconds", hours * 3600}, {"waited_seconds", 0}, {"your_turn_seconds", 0},
                                 {"pieces", QJsonArray{QJsonObject{{"from", "2026-12-23T10:00:00Z"}, {"to", QString("2026-12-23T1%1:00:00Z").arg(hours)}, {"kind", "worked"}}}}};
        };
        lane("gone", true, 9);
        lane("little", false, 1);
        lane("much", false, 5);
        e.env.daemon.timeline.insert("lanes", lanes);
        e.show();
        QStringList order;
        for (int i = 0; i < 3; ++i) order << e.line->lanes()->at(i).value("session").toString();
        QCOMPARE(order, QStringList({"much", "little", "gone"}));
        // An older Core answers the whole span: the axis begins at the first thing all the same.
        QVERIFY(e.line->barOf("much").first().toMap().value("x").toDouble() < 0.05);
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
        QVERIFY(!e.line->longest().contains(QChar(0x202E)));
    }

    // Core names the long times in which nothing happened; each is a narrow break, and the rest gets their room.
    void aBreakIsNarrowAndTheTimesBesideItStayRight()
    {
        Env e;
        e.env.daemon.timeline.insert("from", "2026-12-23T12:00:00Z");
        e.env.daemon.timeline.insert("breaks", QJsonArray{QJsonObject{{"from", "2026-12-23T20:00:00Z"}, {"to", "2026-12-24T06:00:00Z"}}});
        e.line->setWidth(1000);
        e.show();
        QVERIFY(e.env.server.requests().last().second.value("fit").toBool());
        // 10 hours share 972 pixels, and the 10 of the break have 28.
        const QVariantMap wait = e.line->barOf("s-retry").at(1).toMap(); // from 13:14
        QVERIFY2(qAbs(wait.value("x").toDouble() - 0.972 * 74 / 600) < 0.002, qPrintable(wait.value("x").toString()));
        const QVariantMap band = e.line->axis().value("breaks").toList().first().toMap();
        QCOMPARE(band.value("tip").toString(), QString("Nothing happened for 10 h"));
        QCOMPARE(band.value("width").toDouble(), 0.028);
        QStringList labels;
        for (const QVariant &tick : e.line->axis().value("ticks").toList()) labels << tick.toMap().value("text").toString();
        QCOMPARE(labels.count("10 h"), 1);
        // A drag to the right of it chooses the time that is drawn there.
        e.line->zoom(band.value("x").toDouble() + 0.028, 1);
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

    void agentsOfUnderAMinuteAreOneLineThatOpens()
    {
        Env e;
        QJsonArray lanes = e.env.daemon.timeline.value("lanes").toArray();
        for (int i = 0; i < 3; ++i) // one is not called short, as by an older Core
            lanes << QJsonObject{{"session_id", QString("x%1").arg(i)}, {"name", QString("try %1").arg(i)}, {"removed", true}, {"short", i > 0},
                                 {"pieces", QJsonArray{QJsonObject{{"from", QString("2026-12-24T07:0%1:00Z").arg(i)}, {"to", QString("2026-12-24T07:0%1:20Z").arg(i)}, {"kind", "worked"}}}},
                                 {"marks", QJsonArray{}}, {"worked_seconds", 20}, {"waited_seconds", 0}, {"your_turn_seconds", 0}};
        e.env.daemon.timeline.insert("lanes", lanes);
        e.show();
        QCOMPARE(e.line->lanes()->rowCount(), 2);
        QCOMPARE(e.line->shortWords(), QString("3 agents ran for under a minute."));
        e.line->toggleShort();
        QCOMPARE(e.line->lanes()->rowCount(), 5);
        QVERIFY(e.lane("x0").value("line").toString().startsWith("24 Dec "));
        QCOMPARE(e.line->barOf("x0").size(), 1);
        e.line->toggleShort();
        QCOMPARE(e.line->lanes()->rowCount(), 2);
    }

    // Core begins the axis at the others, so a short one may lie before it: it is counted and has no bar.
    void aShortAgentBeforeTheAxisIsStillCounted()
    {
        Env e;
        QJsonArray lanes = e.env.daemon.timeline.value("lanes").toArray();
        lanes << QJsonObject{{"session_id", "x"}, {"name", "early"}, {"removed", true}, {"short", true}, {"marks", QJsonArray{}},
                             {"pieces", QJsonArray{QJsonObject{{"from", "2026-12-23T09:00:00Z"}, {"to", "2026-12-23T09:00:20Z"}, {"kind", "failed"}}}}};
        e.env.daemon.timeline.insert("lanes", lanes);
        e.env.daemon.timeline.insert("from", "2026-12-23T12:00:00Z");
        e.show();
        QCOMPARE(e.line->shortWords(), QString("1 agent ran for under a minute."));
        e.line->toggleShort();
        QVERIFY(e.lane("x").value("line").toString().startsWith("23 Dec "));
        QVERIFY(e.line->barOf("x").isEmpty());
        QVERIFY(e.line->at("x", 0.001).isEmpty());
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

    void aDraggedSpanIsReadAndLeavesNoSpanChosen()
    {
        Env e;
        e.show();
        e.line->zoom(0.5, 0.25);
        QCOMPARE(e.line->span(), QString("custom"));
        QTRY_COMPARE(e.env.server.requests().last().second.value("from").toString(), QString("2026-12-23T17:00:00Z")); // the axis begins at 12:00
        QCOMPARE(e.env.server.requests().last().second.value("to").toString(), QString("2026-12-23T22:00:00Z"));
    }
};

QTEST_MAIN(TstTimeline)
#include "tst_timeline.moc"
