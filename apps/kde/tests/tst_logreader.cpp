// The reader for big logs (spec 0.1.19): only the lines on screen are held, whatever the file is.
#include <QClipboard>
#include <QSignalSpy>

#include "coreenv.h"
#include "models/logreader.h"
#include "stubterminals.h"

using namespace sy;

class TstLogReader : public QObject {
    Q_OBJECT
    struct Env {
        CoreEnv env;
        LogReaderController *log;
        explicit Env() : env([](FakeDaemon &d) { d.seedLogs(); }), log(env.controller.logReader())
        {
            QVERIFY(env.connected());
            env.controller.selectAgent("");
            env.controller.setSection("logs");
        }
        void open()
        {
            log->setVisibleLines(20);
            log->open("/var/log/app/api.log");
            QTRY_COMPARE(log->lines()->rowCount(), 20);
        }
        QVariantMap row(int i) const { return log->lines()->at(i); }
        QJsonObject last(const QString &method) const
        {
            const auto all = env.server.requests();
            for (auto it = all.crbegin(); it != all.crend(); ++it)
                if (it->first == method) return it->second;
            return {};
        }
    };

private slots:
    void tenMillionLinesHoldOnlyThoseOnScreen()
    {
        Env e;
        e.open();
        QCOMPARE(e.log->total(), 10000000.0);
        QCOMPARE(e.row(0).value("number").toString(), QString("1"));
        QVERIFY(e.row(2).value("more").toBool());
        QCOMPARE(e.row(3).value("cut").toString(), QString("cut, 1.3 MB in all"));
        QVERIFY(e.row(4).value("fields").toString().contains("r-17"));
        e.log->scrollTo(e.log->total()); // the end
        QTRY_COMPARE(e.row(19).value("number").toString(), QString("10,000,000"));
        QCOMPARE(e.log->lines()->rowCount(), 20);
        QCOMPARE(e.log->first(), 9999981.0);
        QVERIFY(e.last("logs.lines").value("count").toInt() <= 500);
    }

    // A log's time is the clock as the log wrote it, marked Z: never the zone of this computer.
    void timesAreAsTheLogWroteThem()
    {
        qputenv("TZ", "Asia/Tokyo");
        Env e;
        e.open();
        QCOMPARE(e.row(0).value("time").toString(), QString("00:00:00"));
        qunsetenv("TZ");
    }

    void aLateAnswerNeverLandsOnAnotherLog()
    {
        Env e;
        e.env.daemon.logLinesDeferred = true;
        e.log->setVisibleLines(5);
        e.log->open("/a.log");
        QTRY_COMPARE(e.env.server.countOf("logs.lines"), 1);
        e.env.daemon.logLinesDeferred = false;
        e.log->open("/b.log");
        QTRY_COMPARE(e.log->lines()->rowCount(), 5);
        QTRY_COMPARE(e.env.server.countOf("logs.close"), 1);
        const QString before = e.row(0).value("text").toString();
        e.env.server.release("logs.lines", FakeReply::ok(QJsonObject{{"first", 1}, {"lines", QJsonArray{QJsonObject{{"n", 1}, {"text", "of a"}}}}}));
        QTest::qWait(100);
        QCOMPARE(e.row(0).value("text").toString(), before);
        QCOMPARE(e.log->file().value("path").toString(), QString("/b.log"));
    }

    void nothingIsReadWhileNobodyLooks()
    {
        Env e;
        e.open();
        e.env.controller.setSection("inbox");
        const int asked = int(e.env.server.requests().size());
        e.log->scrollTo(5000);
        QJsonObject file = e.env.daemon.logFile;
        file.insert("id", "L1");
        file.insert("lines", 10000100);
        e.env.daemon.logChanged(file);
        QTest::qWait(150);
        for (int i = asked; i < e.env.server.requests().size(); ++i) QVERIFY(!e.env.server.requests().at(i).first.startsWith("logs."));
        // Back: what was missed is read with logs.get.
        e.env.controller.setSection("logs");
        QTRY_COMPARE(e.env.server.countOf("logs.get"), 1);
        QTRY_COMPARE(e.row(0).value("number").toString(), QString("5,000"));
    }

    void theEventCarriesTheWholeFileAndFollowGoesToTheEnd()
    {
        Env e;
        e.open();
        e.log->setFollow(true);
        QTRY_COMPARE(e.log->first(), 9999981.0);
        QJsonObject file = e.env.daemon.logFile;
        file.insert("id", "L1");
        file.insert("lines", 10000100);
        e.env.daemon.logTotal = 10000100;
        e.env.daemon.logChanged(file);
        QTRY_COMPARE(e.log->first(), 10000081.0);
        QTRY_COMPARE(e.row(19).value("number").toString(), QString("10,000,100"));
        file.insert("id", "other");
        file.insert("lines", 3);
        e.env.daemon.logChanged(file);
        QTest::qWait(100);
        QCOMPARE(e.log->total(), 10000100.0);
    }

    // Core looks at a growing file only while the reader asks.
    void followingAsksWhileOnScreen()
    {
        Env e;
        e.log->setEvery(20);
        e.open();
        QTest::qWait(100);
        QCOMPARE(e.env.server.countOf("logs.get"), 0);
        e.log->setFollow(true);
        QTRY_VERIFY(e.env.server.countOf("logs.get") >= 3);
        e.env.controller.setSection("inbox");
        QTest::qWait(50);
        const int asked = e.env.server.countOf("logs.get");
        QTest::qWait(100);
        QCOMPARE(e.env.server.countOf("logs.get"), asked);
    }

    void matchesCountWhileSearchingAndTheEventEndsIt()
    {
        Env e;
        e.open();
        e.log->filter("timeout", false, {"error"});
        QTRY_COMPARE(e.log->total(), 1240.0);
        QCOMPARE(e.last("logs.filter").value("words").toString(), QString("timeout"));
        QCOMPARE(e.log->matches(), QString("1,240 matches, searching"));
        QCOMPARE(e.log->matchedSize(), QString("310 KB"));
        QTRY_COMPARE(e.row(0).value("number").toString(), QString("7"));
        QJsonObject done = e.env.daemon.logMatches;
        done.insert("state", "ready");
        done.insert("matches", 1300);
        e.env.daemon.logFilterChanged("L1", done);
        QTRY_COMPARE(e.log->matches(), QString("1,300 matches"));
        // A pattern that does not compile says so, and what was shown stays.
        e.log->filter("(", true, {});
        QTRY_VERIFY(!e.log->problem().isEmpty());
        QCOMPARE(e.log->total(), 1300.0);
        e.log->filter("", false, {});
        QTRY_COMPARE(e.log->total(), 10000000.0);
        QVERIFY(!e.log->filtered());
    }

    void clearSendsAFilterWithNothingSetWhichEndsTheSearch()
    {
        Env e;
        e.open();
        e.log->filter("timeout", false, {"error"});
        QTRY_VERIFY(e.log->filtered());
        e.log->clearFilter();
        QTRY_COMPARE(e.env.server.countOf("logs.filter"), 2);
        QCOMPARE(e.last("logs.filter").keys(), QStringList{"id"});
        QVERIFY(!e.log->filtered());
        QCOMPARE(e.log->total(), 10000000.0);
    }

    void afterAReconnectTheAppGoesOnWithItsId()
    {
        Env e;
        e.open();
        e.log->scrollTo(100);
        QTRY_COMPARE(e.row(0).value("number").toString(), QString("100"));
        e.log->setSupported(true); // what a new connection does
        QTRY_COMPARE(e.env.server.countOf("logs.get"), 1);
        QCOMPARE(e.last("logs.get").value("id").toString(), QString("L1"));
        QCOMPARE(e.env.server.countOf("logs.open"), 1);
        // Core closed it meanwhile: the same file again, at the same line.
        e.env.daemon.logGone = true;
        e.log->setSupported(true);
        QTRY_COMPARE(e.env.server.countOf("logs.open"), 2);
        QCOMPARE(e.last("logs.open").value("path").toString(), QString("/var/log/app/api.log"));
        QTRY_COMPARE(e.row(0).value("number").toString(), QString("100"));
    }

    void jumpCopyAndGive()
    {
        StubTerminals terminals;
        Env e;
        e.env.controller.question()->setTerminals(&terminals);
        e.open();
        QVERIFY(!e.log->goToTime("soon"));
        QVERIFY(e.log->goToTime("14:02"));
        QTRY_COMPARE(e.log->first(), 5000000.0);
        QCOMPARE(e.last("logs.at").value("time").toString(), QString("2026-12-23T14:02:00Z"));
        QTRY_COMPARE(e.row(0).value("number").toString(), QString("5,000,000"));
        e.log->select(5000001, false);
        e.log->select(5000003, true);
        QSignalSpy copied(e.log, &LogReaderController::copyRequested);
        e.log->copySelected();
        QTRY_COMPARE(copied.size(), 1);
        QCOMPARE(copied.at(0).at(0).toString().split('\n').size(), 3);
        const QString agent = e.env.controller.liveAgents().first().toMap().value("id").toString();
        // A half-typed line: Core is not asked to write anything, and what is typed meanwhile stops the paste.
        terminals.used.inputAt = QDateTime::currentDateTimeUtc();
        e.log->give(agent, false);
        QCOMPARE(e.log->said(), QString("There is a line in its terminal. Nothing was sent."));
        QCOMPARE(e.env.server.countOf("logs.give"), 0);
        terminals.used = {};
        e.log->give(agent, false);
        terminals.used.inputAt = QDateTime::currentDateTimeUtc();
        ++terminals.used.inputs;
        QTRY_COMPARE(e.env.server.countOf("logs.give"), 1);
        QTRY_COMPARE(e.log->said(), QString("There is a line in its terminal. Nothing was sent."));
        QCOMPARE(terminals.all(), QString());
        terminals.used = {};
        e.log->give(agent, false);
        QTRY_VERIFY(terminals.all().contains("api-lines.log"));
        QCOMPARE(e.last("logs.give").value("from_line").toInt(), 5000001);
        QCOMPARE(e.last("logs.give").value("to_line").toInt(), 5000003);
        QVERIFY(!terminals.all().contains('\r')); // the owner sends it
    }
};

QTEST_MAIN(TstLogReader)
#include "tst_logreader.moc"
