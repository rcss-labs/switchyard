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
        // A pattern that does not compile says so, and the old matches do not stand under it.
        e.log->filter("(", true, {});
        QTRY_VERIFY(!e.log->problem().isEmpty());
        QVERIFY(!e.log->filtered());
        QCOMPARE(e.log->total(), 10000000.0);
        QTRY_COMPARE(e.last("logs.filter").keys(), QStringList{"id"});
        QCOMPARE(e.log->words(), QString("("));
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

    void aReplacedFileDropsWhatWasReadAndSelected()
    {
        Env e;
        e.env.daemon.logFile.remove("notes"); // not replaced yet
        e.env.daemon.logFile.remove("generation"); // a Core that does not say it
        e.open();
        e.log->scrollTo(1000);
        QTRY_COMPARE(e.row(0).value("number").toString(), QString("1,000"));
        e.log->select(1002, false);
        const int asked = e.env.server.countOf("logs.lines");
        QJsonObject file = e.env.daemon.logFile;
        file.insert("id", "L1");
        file.insert("lines", 10000500);
        file.insert("notes", QJsonArray{"The file was replaced and was read anew."});
        e.env.daemon.logChanged(file);
        QTRY_VERIFY(e.env.server.countOf("logs.lines") > asked);
        QCOMPARE(e.log->selectedFrom(), 0.0);
        QTRY_COMPARE(e.log->first(), 1000.0);
        // Read again from its start, or smaller: the same.
        for (const auto &[key, value] : {std::pair{"state", QJsonValue("reading")}, std::pair{"bytes", QJsonValue(10)}}) {
            file.insert("state", "ready");
            e.env.daemon.logChanged(file);
            QTest::qWait(50);
            e.log->select(1002, false);
            file.insert(key, value);
            e.env.daemon.logChanged(file);
            QTRY_COMPARE(e.log->selectedFrom(), 0.0);
        }
    }

    // What Core says of a file that was read anew: the generation alone, with nothing else to see it by.
    static void replace(Env &e, int generation, qint64 lines)
    {
        QJsonObject file = e.env.daemon.logsOpen.value("L1");
        file.insert("generation", generation);
        file.insert("lines", lines);
        e.env.daemon.logsOpen.insert("L1", file);
        e.env.daemon.logTotal = lines;
    }

    void everyReplacementIsSeenByItsGeneration()
    {
        Env e;
        e.open();
        e.log->scrollTo(1000);
        QTRY_COMPARE(e.row(0).value("number").toString(), QString("1,000"));
        for (int generation = 2; generation <= 3; ++generation) { // bigger each time, and never seen "reading"
            e.log->select(1002, false);
            replace(e, generation, 10000000 + generation * 100);
            e.env.daemon.logChanged(e.env.daemon.logsOpen.value("L1"));
            QTRY_COMPARE(e.log->selectedFrom(), 0.0);
            QTRY_COMPARE(e.last("logs.lines").value("generation").toInt(), generation);
            QTRY_COMPARE(e.log->lines()->rowCount(), 20);
            QCOMPARE(e.log->first(), 1000.0);
        }
        // Older news changes nothing.
        e.log->select(1002, false);
        QJsonObject old = e.env.daemon.logsOpen.value("L1");
        old.insert("generation", 2);
        old.insert("lines", 5);
        e.env.daemon.logChanged(old);
        QTest::qWait(100);
        QCOMPARE(e.log->total(), 10000300.0);
        QCOMPARE(e.log->selectedFrom(), 1002.0);
    }

    void aLateAnswerOfTheOldFileIsDropped()
    {
        Env e;
        e.open();
        e.env.daemon.logLinesDeferred = true;
        e.log->scrollTo(5000);
        QTRY_COMPARE(e.env.server.countOf("logs.lines"), 2);
        e.env.daemon.logLinesDeferred = false;
        replace(e, 2, 10000100);
        e.env.daemon.logChanged(e.env.daemon.logsOpen.value("L1"));
        QTRY_COMPARE(e.row(0).value("number").toString(), QString("5,000"));
        e.env.server.release("logs.lines", FakeReply::ok(QJsonObject{{"first", 5000}, {"generation", 1},
                             {"lines", QJsonArray{QJsonObject{{"n", 5000}, {"text", "of the old file"}}}}}));
        QTest::qWait(100);
        QCOMPARE(e.log->lines()->rowCount(), 20);
        QVERIFY(e.row(0).value("text").toString() != "of the old file");
    }

    void theFiltersCountsOfTheOldFileAreForgotten()
    {
        Env e;
        e.open();
        e.log->filter("timeout", false, {});
        QTRY_COMPARE(e.log->total(), 1240.0);
        e.env.daemon.logMatches.insert("matches", 30);
        replace(e, 2, 10000100);
        e.env.daemon.logChanged(e.env.daemon.logsOpen.value("L1"));
        QTRY_COMPARE(e.log->total(), 30.0);
        QJsonObject old = e.env.daemon.logMatches;
        old.insert("generation", 1);
        old.insert("matches", 1240);
        e.env.daemon.logFilterChanged("L1", old);
        QTest::qWait(100);
        QCOMPARE(e.log->total(), 30.0);
    }

    void nothingOfAnotherFileIsCopiedOrGiven()
    {
        StubTerminals terminals;
        Env e;
        e.env.controller.question()->setTerminals(&terminals);
        e.open();
        const QString agent = e.env.controller.liveAgents().first().toMap().value("id").toString();
        QSignalSpy copied(e.log, &LogReaderController::copyRequested);
        e.log->select(3, false);
        replace(e, 2, 10000100); // and no word of it yet
        e.log->copySelected();
        QTRY_COMPARE(e.log->said(), QString("The file was replaced. Nothing was copied."));
        QCOMPARE(e.last("logs.lines").contains("generation"), true);
        QTRY_COMPARE(e.log->selectedFrom(), 0.0);
        QCOMPARE(copied.size(), 0);
        QTRY_COMPARE(e.last("logs.lines").value("generation").toInt(), 2);
        e.log->select(3, false);
        replace(e, 3, 10000200);
        e.log->give(agent, false);
        QTRY_COMPARE(e.log->said(), QString("The file was replaced. Nothing was given."));
        QCOMPARE(e.last("logs.give").value("generation").toInt(), 2);
        QCOMPARE(terminals.all(), QString());
        QTRY_COMPARE(e.log->selectedFrom(), 0.0);
    }

    void underAFilterTheSelectionIsGivenByMatchNumbers()
    {
        StubTerminals terminals;
        Env e;
        e.env.controller.question()->setTerminals(&terminals);
        e.open();
        e.log->filter("timeout", false, {});
        QTRY_COMPARE(e.log->total(), 1240.0);
        e.log->select(2, false);
        e.log->select(4, true);
        e.log->give(e.env.controller.liveAgents().first().toMap().value("id").toString(), false);
        QTRY_VERIFY(terminals.all().contains("api-lines.log"));
        const QJsonObject sent = e.last("logs.give");
        QCOMPARE(sent.value("filter_id").toString(), QString("f1"));
        QCOMPARE(sent.value("from_line").toInt(), 2);
        QCOMPARE(sent.value("to_line").toInt(), 4);
    }

    void whatWasSetIsKeptWhenCoreForgotTheLog()
    {
        Env e;
        e.open();
        e.log->filter("timeout", false, {"error"});
        QTRY_COMPARE(e.log->total(), 1240.0);
        e.log->scrollTo(500);
        QTRY_COMPARE(e.row(0).value("number").toString(), QString("3,500"));
        e.log->select(502, false);
        // Where the log begins moves while it is read: it is the same log.
        QJsonObject file = e.env.daemon.logsOpen.value("L1");
        file.insert("from", "2026-12-20T00:00:00Z");
        e.env.daemon.logChanged(file);
        QTest::qWait(100);
        QCOMPARE(e.log->selectedFrom(), 502.0);
        e.env.daemon.logGone = true; // Core restarted
        e.log->setSupported(true);
        QTRY_COMPARE(e.env.server.countOf("logs.open"), 2);
        QTRY_COMPARE(e.env.server.countOf("logs.filter"), 2);
        QCOMPARE(e.last("logs.filter").value("words").toString(), QString("timeout"));
        QCOMPARE(e.last("logs.filter").value("levels").toArray(), QJsonArray{"error"});
        QTRY_COMPARE(e.log->first(), 500.0);
        QCOMPARE(e.log->selectedFrom(), 502.0);
        QCOMPARE(e.log->words(), QString("timeout"));
    }

    void followIsKeptWhenCoreForgotTheLog()
    {
        Env e;
        e.open();
        e.log->setFollow(true);
        e.env.daemon.logGone = true;
        e.log->setSupported(true);
        QTRY_COMPARE(e.env.server.countOf("logs.open"), 2);
        e.env.daemon.logGone = false;
        QTRY_VERIFY(e.log->follow());
        QTRY_COMPARE(e.log->first(), 9999981.0);
    }

    void aLogThatAFifthPushedOutComesBackAsItWas()
    {
        Env e;
        e.open();
        e.log->filter("timeout", false, {});
        QTRY_COMPARE(e.log->total(), 1240.0);
        e.log->scrollTo(300);
        for (const char *path : {"/b.log", "/c.log", "/d.log", "/e.log"}) {
            e.log->open(path);
            QTRY_COMPARE(e.log->file().value("path").toString(), QString(path));
        }
        QCOMPARE(e.log->tabs().size(), 4);
        e.log->open("/var/log/app/api.log");
        QTRY_COMPARE(e.log->words(), QString("timeout"));
        QTRY_COMPARE(e.log->first(), 300.0);
        // Closed by the owner, it is forgotten.
        e.log->close();
        e.log->open("/var/log/app/api.log");
        QTRY_VERIFY(!e.log->file().isEmpty());
        QCOMPARE(e.log->words(), QString());
    }

    void takingTheFilterAwayGoesToTheSelectedOrTopMatch()
    {
        Env e;
        e.open();
        e.log->filter("", false, {"error"});
        QTRY_COMPARE(e.log->total(), 1240.0);
        e.log->scrollTo(700);
        QTRY_COMPARE(e.row(0).value("number").toString(), QString("4,900"));
        e.log->filter("", false, {});
        QTRY_VERIFY(!e.log->filtered());
        QVERIFY(e.log->first() <= 4900 && e.log->first() + 20 > 4900);
        QCOMPARE(e.log->selectedFrom(), 4900.0);
        e.log->filter("", false, {"error"});
        QTRY_COMPARE(e.log->total(), 1240.0);
        QTRY_COMPARE(e.row(0).value("number").toString(), QString("7"));
        e.log->select(3, false);
        e.log->clearFilter();
        QCOMPARE(e.log->selectedFrom(), 21.0);
    }

    void goToTakesALineNumberAndADateWithoutThisComputersZone()
    {
        qputenv("TZ", "Europe/Berlin");
        Env e;
        e.open();
        QVERIFY(e.log->goToTime("5,000,000"));
        QTRY_COMPARE(e.log->first(), 5000000.0);
        QCOMPARE(e.env.server.countOf("logs.at"), 0);
        for (const auto &[typed, sent] : {std::pair{"2026-03-29 02:30", "2026-03-29T02:30:00Z"}, std::pair{"2026-12-23T14:02", "2026-12-23T14:02:00Z"},
                                          std::pair{"2026-12-23T14:02:10Z", "2026-12-23T14:02:10Z"}}) {
            const int asked = e.env.server.countOf("logs.at");
            QVERIFY2(e.log->goToTime(typed), typed);
            QTRY_COMPARE(e.env.server.countOf("logs.at"), asked + 1);
            QCOMPARE(e.last("logs.at").value("time").toString(), QString(sent));
        }
        // With a filter on, a line number is a line of the file: the filter goes.
        e.log->filter("timeout", false, {});
        QTRY_VERIFY(e.log->filtered());
        QVERIFY(e.log->goToTime("123"));
        QVERIFY(!e.log->filtered());
        QVERIFY(e.log->first() <= 123 && e.log->first() + 20 > 123);
        qunsetenv("TZ");
    }

    void smallStepsOfATouchpadAddUp()
    {
        Env e;
        e.open();
        for (int i = 0; i < 40; ++i) e.log->scrollBy(0.375);
        QCOMPARE(e.log->first(), 16.0);
        for (int i = 0; i < 40; ++i) e.log->scrollBy(-0.375);
        QCOMPARE(e.log->first(), 1.0);
    }

    void followJumpsOnlyForNewLinesSeenFromTheEnd()
    {
        Env e;
        e.log->setEvery(20);
        e.open();
        e.log->setFollow(true);
        QTRY_COMPARE(e.log->first(), 9999981.0);
        e.log->scrollBy(-100);
        QJsonObject file = e.env.daemon.logsOpen.value("L1");
        e.env.daemon.logChanged(file); // nothing new
        file.insert("lines", 10000100); // new lines, but the owner is higher up
        e.env.daemon.logsOpen.insert("L1", file);
        e.env.daemon.logChanged(file);
        QTRY_COMPARE(e.log->total(), 10000100.0);
        QCOMPARE(e.log->first(), 9999881.0);
        QVERIFY(e.log->goToTime("14:02"));
        QTRY_VERIFY(!e.log->follow());
        const int asked = e.env.server.countOf("logs.get");
        QTest::qWait(100);
        QVERIFY(e.env.server.countOf("logs.get") <= asked + 1);
    }

    void aProblemGoesAfterAGoodReading()
    {
        Env e;
        e.open();
        e.env.server.setHandler("logs.lines", [](const QJsonObject &) { return FakeReply::error(-32000, "the disk is busy"); });
        e.log->scrollTo(3000);
        QTRY_COMPARE(e.log->problem(), QString("the disk is busy"));
        e.env.server.setHandler("logs.lines", [&e](const QJsonObject &p) { return FakeReply::ok(e.env.daemon.logLines(p)); });
        e.log->scrollTo(4000);
        QTRY_COMPARE(e.log->problem(), QString());
    }

    void copyTakesAllTheSelectedLinesUpToOneMegabyte()
    {
        Env e;
        e.open();
        e.log->select(100, false);
        e.log->select(2099, true);
        QSignalSpy copied(e.log, &LogReaderController::copyRequested);
        e.log->copySelected();
        QTRY_COMPARE(copied.size(), 1);
        QCOMPARE(copied.at(0).at(0).toString().count('\n') + 1, 2000);
        e.log->select(1, false);
        e.log->select(200000, true);
        e.log->copySelected();
        QTRY_COMPARE_WITH_TIMEOUT(copied.size(), 2, 20000);
        const QString text = copied.at(1).at(0).toString();
        QVERIFY(text.toUtf8().size() <= 1024 * 1024 && text.toUtf8().size() > 1000000);
        QVERIFY(e.log->said().startsWith("Copied the first "));
    }

    void severalLogsAreOpenAtOnceAndCoreKeepsFour()
    {
        Env e;
        e.open();
        e.log->scrollTo(500);
        QTRY_COMPARE(e.row(0).value("number").toString(), QString("500"));
        e.log->filter("timeout", false, {});
        QTRY_VERIFY(e.log->filtered());
        e.log->open("/var/log/other.log");
        QTRY_COMPARE(e.log->file().value("name").toString(), QString("other.log"));
        QVERIFY(!e.log->filtered());
        QCOMPARE(e.log->tabs().size(), 2);
        QCOMPARE(e.env.server.countOf("logs.close"), 0);
        e.log->showTab(0);
        QCOMPARE(e.log->file().value("name").toString(), QString("api.log"));
        QVERIFY(e.log->filtered());
        QCOMPARE(e.log->words(), QString("timeout"));
        QTRY_VERIFY(e.log->lines()->rowCount() > 0);
        e.log->open("/var/log/other.log"); // there already: shown, not opened twice
        QCOMPARE(e.env.server.countOf("logs.open"), 2);
        for (const char *path : {"/c.log", "/d.log", "/e.log"}) {
            e.log->open(path);
            QTRY_COMPARE(e.log->file().value("path").toString(), QString(path));
        }
        QCOMPARE(e.log->tabs().size(), 4);
        QCOMPARE(e.env.server.countOf("logs.close"), 1);
        QCOMPARE(e.last("logs.close").value("id").toString(), QString("L1")); // looked at longest ago
        e.log->close();
        QCOMPARE(e.log->tabs().size(), 3);
        QVERIFY(!e.log->file().isEmpty());
    }

    void turnedTextIsSpelledOut()
    {
        Env e;
        e.env.server.setHandler("logs.lines", [](const QJsonObject &) {
            return FakeReply::ok(QJsonObject{{"first", 1}, {"lines", QJsonArray{QJsonObject{{"n", 1}, {"text", QString::fromUtf8("  a\u202Eb")}}}}});
        });
        e.log->setVisibleLines(20);
        e.log->open(QString::fromUtf8("/var/log/x\u202Ey.log"));
        QTRY_COMPARE(e.log->lines()->rowCount(), 1);
        QCOMPARE(e.row(0).value("text").toString(), QString("  a\\u{202e}b"));
        QCOMPARE(e.log->file().value("name").toString(), QString("x\\u{202e}y.log"));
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
