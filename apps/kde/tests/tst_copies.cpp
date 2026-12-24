// "Free disk space" (spec 0.1.14): what may be removed, what is sent, and what is said about it.
#include "coreenv.h"
#include "models/copies.h"

using namespace sy;

class TstCopies : public QObject {
    Q_OBJECT
    static QVariantMap view(CopiesController *c) { return c->view(); }
    static QVariantList rows(CopiesController *c) { return view(c).value("rows").toList(); }
    static QVariantMap row(CopiesController *c, const QString &id)
    {
        for (const QVariant &r : rows(c))
            if (r.toMap().value("id").toString() == id) return r.toMap();
        return {};
    }
    static QStringList ids(const QVariant &list)
    {
        QStringList out;
        for (const QVariant &r : list.toList()) out << r.toMap().value("id").toString();
        return out;
    }
    static QStringList sent(const QJsonObject &params)
    {
        QStringList out;
        for (const auto &id : params.value("ids").toArray()) out << id.toString();
        return out;
    }
    static QString text(const QVariantMap &map, const char *key) { return map.value(key).toString(); }
    /// Connected, with the card on screen and the list read.
    static CopiesController *opened(CoreEnv &env)
    {
        CopiesController *c = env.controller.copies();
        c->setShown(true);
        if (!QTest::qWaitFor([&] { return view(c).value("loaded").toBool(); }, 4000)) qFatal("no list");
        return c;
    }
    static void seed(FakeDaemon &d) { d.seedCopies(); }

private slots:
    void aCoreWithoutTheCapabilityHasNoCardAndNothingIsAskedUnseen()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        CopiesController *c = env.controller.copies();
        QVERIFY(c->supported());
        QTest::qWait(150);
        QCOMPARE(env.server.countOf("copies.list"), 0); // an unopened card measures nothing
        CoreEnv older;
        QVERIFY(older.connected());
        older.controller.copies()->setShown(true);
        QTest::qWait(150);
        QVERIFY(!older.controller.copies()->supported());
        QCOMPARE(older.server.countOf("copies.list"), 0);
    }

    void rowsAreLargestFirstAndOnlyWhatIsMeasuredIsCounted()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        QCOMPARE(ids(view(c).value("rows")), (QStringList{"a", "b", "c", "d", "f", "g", "h", "e"}));
        QCOMPARE(text(view(c), "total"), QString("More than 55 GB in 8 copies, 1 not measured"));
        QCOMPARE(text(view(c), "merged"), QString("5 are merged and have no changes"));
        QCOMPARE(text(view(c), "button"), QString("Free more than 38 GB and 1 not measured"));
        QCOMPARE(text(row(c, "d"), "size"), QString("more than 7 GB"));
        QCOMPARE(text(row(c, "e"), "size"), QString("not measured"));
        QCOMPARE(text(row(c, "a"), "label"), QString("infra \u00b7 DO-4501-eks-addons"));
        QCOMPARE(text(row(c, "a"), "summary"), QString("merged 9 days ago \u00b7 nothing unsaved"));
        QCOMPARE(text(row(c, "b"), "summary"), QString("merged 9 days ago \u00b7 nothing unsaved \u00b7 its agent will be finished"));
        QCOMPARE(text(row(c, "c"), "summary"), QString("not merged \u00b7 2 commits only here"));
        QCOMPARE(text(row(c, "e"), "summary"), QString("nothing unsaved"));
        QCOMPARE(text(row(c, "g"), "summary"), QString("not merged \u00b7 1 file git ignores: .idea/ \u00b7 3 files changed"));
        QCOMPARE(text(row(c, "h"), "summary"), QString("not merged \u00b7 a program is working in this folder"));
        QCOMPARE(row(c, "g").value("buildNames").toStringList(), QStringList{".idea"});
        QVERIFY(!row(c, "c").value("canFree").toBool());
    }

    void namesFromOutsideAreShownAsTheyAre()
    {
        CoreEnv env([](FakeDaemon &d) {
            d.seedCopies();
            d.copies[0].insert("branch", QString("a\nb\u202Ec"));
            d.copies[0].insert("path", QString("/home/sam/switchyard/worktrees/infra/a\nb"));
        });
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        QCOMPARE(text(row(c, "a"), "label"), QString("infra \u00b7 a\\nb\\u{202e}c"));
        QCOMPARE(text(row(c, "a"), "path"), QString("/home/sam/switchyard/worktrees/infra/a\\nb"));
    }

    void onlyWhatWasShownAndStayedTickedIsSentAndOnce()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        c->confirm(); // nothing was shown yet
        c->askFree("c"); // a kept copy cannot be chosen
        QVERIFY(c->confirmation().isEmpty());
        c->askFree();
        QCOMPARE(ids(c->confirmation().value("rows")), (QStringList{"a", "b", "d", "f", "e"}));
        QCOMPARE(text(c->confirmation(), "finishing"), QString("1 agent will be finished"));
        QVERIFY(text(c->confirmation(), "warning").contains("A scratch folder cannot be brought back."));
        c->toggle("e");
        c->toggle("f");
        QCOMPARE(text(c->confirmation(), "button"), QString("Free more than 33 GB"));
        QVERIFY(!text(c->confirmation(), "warning").contains("scratch"));
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("copies.free"), 0);
        c->confirm();
        c->confirm(); // a double click
        QTRY_VERIFY(view(c).value("job").toMap().value("running").toBool());
        c->askFree(); // while the job runs
        QVERIFY(c->confirmation().isEmpty());
        QCOMPARE(env.daemon.copyFrees.size(), 1);
        QCOMPARE(sent(env.daemon.copyFrees[0]), (QStringList{"a", "b", "d"}));
        QCOMPARE(text(row(c, "a"), "state"), QString("removing"));
        QCOMPARE(text(row(c, "b"), "state"), QString("waiting"));
        QCOMPARE(text(row(c, "f"), "state"), QString());
    }

    void aListThatChangedUnderTheQuestionIsShownAgainAndNotFreed_data()
    {
        QTest::addColumn<QString>("field");
        QTest::addColumn<QJsonValue>("value");
        QTest::newRow("another path") << "path" << QJsonValue("/home/sam/elsewhere");
        QTest::newRow("another branch") << "branch" << QJsonValue("main");
        QTest::newRow("now finishes its agent") << "finishes_agent" << QJsonValue(true);
        QTest::newRow("kept by now") << "removable" << QJsonValue(false);
    }
    void aListThatChangedUnderTheQuestionIsShownAgainAndNotFreed()
    {
        QFETCH(QString, field);
        QFETCH(QJsonValue, value);
        CoreEnv env(seed);
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        c->askFree();
        c->toggle("f");
        env.daemon.copies[0].insert("bytes", 1);
        env.daemon.pushCopies();
        QTRY_COMPARE(text(row(c, "a"), "size"), QString("1 bytes"));
        QVERIFY(!c->confirmation().value("changed").toBool()); // a size alone changes nothing that would be done
        env.daemon.copies[0].insert(field, value);
        env.daemon.pushCopies();
        QTRY_VERIFY(c->confirmation().value("changed").toBool());
        QVERIFY(!c->confirmation().value("canFree").toBool());
        c->confirm();
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("copies.free"), 0);
        c->showNewList();
        QVERIFY(!c->confirmation().value("changed").toBool());
        for (const QVariant &r : c->confirmation().value("rows").toList())
            if (r.toMap().value("id").toString() == "f") QVERIFY(!r.toMap().value("ticked").toBool()); // still taken out
    }

    void whatWasKeptAtTheLastMomentSaysWhyAndAResultIsSaid()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        c->askFree();
        c->confirm();
        QTRY_VERIFY(view(c).value("job").toMap().value("running").toBool());
        env.daemon.moveJob("a", "removed");
        env.daemon.moveJob("b", "kept", "1 new file.");
        env.daemon.pushCopies(false); // only the job moved
        QTRY_COMPARE(row(c, "a"), QVariantMap());
        QCOMPARE(text(row(c, "b"), "stateText"), QString("Kept: 1 new file."));
        c->stop();
        QTRY_VERIFY(view(c).value("job").toMap().value("stopping").toBool());
        QCOMPARE(env.daemon.copyStops, 1);
        env.daemon.endJob(14'200'000'000);
        env.daemon.pushCopies();
        QTRY_COMPARE(text(view(c), "result"),
                     QString("Freed 14.2 GB. 1 copy was kept: shop-api \u00b7 fix-uploads, 1 new file. Stopped before the other 3."));
        c->dismissResult();
        QCOMPARE(text(view(c), "result"), QString());
        QCOMPARE(text(row(c, "b"), "state"), QString());
    }

    void aJobThatEndedBeforeThisAppStartedSaysNothing()
    {
        CoreEnv env([](FakeDaemon &d) {
            d.seedCopies();
            d.job = QJsonObject{{"total", 1}, {"done", 1}, {"freed_bytes", 5}, {"stopping", false},
                                {"finished_at", QDateTime::currentDateTimeUtc().addSecs(-3600).toString(Qt::ISODate)},
                                {"results", QJsonArray{QJsonObject{{"id", "a"}, {"state", "kept"}, {"removed", false}, {"reason", "old"}}}}};
        });
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        QCOMPARE(text(view(c), "result"), QString());
        QCOMPARE(text(row(c, "a"), "state"), QString());
    }

    void anUnknownOutcomeIsNeitherRemovedNorKeptAndCannotBeBroughtBack()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        c->askFree("a");
        c->confirm();
        QTRY_VERIFY(view(c).value("job").toMap().value("running").toBool());
        QJsonObject entry = env.daemon.removedCopies[0];
        entry.insert("id", "a");
        entry.insert("not_known", true);
        env.daemon.removedCopies << entry;
        env.daemon.moveJob("a", "not_known", "studio did not answer");
        env.daemon.endJob(0);
        env.daemon.pushCopies();
        QTRY_VERIFY(text(view(c), "result").contains("not known yet whether it was removed"));
        QVERIFY(!text(view(c), "result").contains("kept"));
        QVERIFY(!text(view(c), "result").contains("Nothing was removed"));
        QCOMPARE(text(row(c, "a"), "state"), QString("unknown"));
        QVERIFY(!row(c, "a").value("canFree").toBool());
        for (const QVariant &r : view(c).value("removed").toList())
            if (r.toMap().value("id").toString() == "a") QVERIFY(r.toMap().value("notKnown").toBool());
        c->restore("a");
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("copies.restore"), 0);
    }

    void aLostConnectionKeepsTheResultsThatArrivedAndSaysTheRestIsNotKnown()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        c->askFree();
        c->confirm();
        QTRY_VERIFY(view(c).value("job").toMap().value("running").toBool());
        env.daemon.moveJob("a", "removed");
        env.daemon.moveJob("b", "kept", "locked by you");
        env.daemon.pushCopies(false);
        QTRY_COMPARE(text(row(c, "b"), "state"), QString("kept"));
        env.daemon.listDeferred = true;
        env.server.dropClients();
        QTRY_VERIFY(!text(view(c), "notice").isEmpty());
        QVERIFY(text(view(c), "notice").contains("not known"));
        QCOMPARE(row(c, "a"), QVariantMap()); // removed stays removed
        QCOMPARE(text(row(c, "b"), "stateText"), QString("Kept: locked by you"));
        for (const char *id : {"d", "f", "e"}) QCOMPARE(text(row(c, id), "state"), QString("unknown"));
        QVERIFY(view(c).value("busy").toBool());
        // Core answers again, with a list made now.
        QTRY_VERIFY(env.server.countOf("copies.list") >= 2);
        env.daemon.listDeferred = false;
        env.daemon.job.reset();
        env.daemon.pushCopies();
        QTRY_COMPARE(text(row(c, "d"), "state"), QString());
        QVERIFY(text(view(c), "notice").contains("read again"));
        QVERIFY(!view(c).value("busy").toBool());
    }

    void aConnectionThatDropsBeforeCoreAnswersFreeLeavesNothingHanging()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        env.daemon.freeDeferred = true;
        c->askFree();
        c->confirm();
        QTRY_COMPARE(env.server.countOf("copies.free"), 1);
        env.server.dropClients();
        QTRY_VERIFY(env.server.countOf("copies.list") >= 2); // read again once Core is back
        QTRY_VERIFY(text(view(c), "notice").contains("read again"));
        QTRY_VERIFY(!view(c).value("loading").toBool());
        QVERIFY(!view(c).value("busy").toBool());
        QCOMPARE(env.server.countOf("copies.free"), 1);
    }

    void aRefusalRemovesNothingAndSaysWhy()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        env.daemon.freeFailure = {error_code::Conflict, "a job is running"};
        c->askFree();
        c->confirm();
        QTRY_COMPARE(text(view(c), "notice"), QString("Nothing was removed: a job is running"));
        QCOMPARE(text(row(c, "a"), "state"), QString());
        QVERIFY(!view(c).value("busy").toBool());
    }

    void bringBackAsksOnceAndSaysWhatStandsInTheWay()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        QCOMPARE(ids(view(c).value("removed")), QStringList{"z"});
        env.daemon.restoreFailure = {error_code::Conflict, "the branch is gone"};
        c->restore("z");
        c->restore("z");
        QTRY_COMPARE(view(c).value("removed").toList()[0].toMap().value("problem").toString(), QString("the branch is gone"));
        QCOMPARE(env.daemon.copyRestores.size(), 1);
        env.daemon.restoreFailure.reset();
        c->restore("z");
        QTRY_VERIFY(view(c).value("removed").toList().isEmpty());
    }

    void anAgentWhoseCopyWasRemovedOffersBringBackForAWorktreeOnly()
    {
        CoreEnv env([](FakeDaemon &d) {
            d.seedCopies();
            d.removedCopies[0].insert("session_id", "s1");
            d.sessions["s1"].copyRemovedAt = QDateTime::currentDateTimeUtc().addDays(-1);
            d.sessions["s2"].copyRemovedAt = d.sessions["s1"].copyRemovedAt;
            d.sessions["s2"].workspaceKind = WorkspaceKind::Scratch;
            d.sessions["s3"].copyRemovedAt = QDateTime::currentDateTimeUtc().addDays(-8);
        });
        QVERIFY(env.connected());
        CopiesController *c = env.controller.copies();
        QVERIFY(c->bar("s1").value("shown").toBool());
        QVERIFY(text(c->bar("s1"), "words").startsWith("Its copy was removed on "));
        QVERIFY(c->bar("s1").value("offered").toBool());
        QVERIFY(c->bar("s2").value("scratch").toBool());
        QVERIFY(!c->bar("s2").value("offered").toBool());
        QVERIFY(!c->bar("s3").value("offered").toBool()); // older than the seven days
        QVERIFY(!c->bar("s4").value("shown").toBool());
        QCOMPARE(env.server.countOf("copies.list"), 0);
        c->restoreFor("s1"); // the list was never opened: it is read first
        QTRY_COMPARE(env.daemon.copyRestores.size(), 1);
        QCOMPARE(env.daemon.copyRestores[0].value("id").toString(), QString("z"));
    }

    void aLostBringBackFromAnAgentsPageReadsTheListOnceCoreIsBack()
    {
        CoreEnv env([](FakeDaemon &d) {
            d.seedCopies();
            d.removedCopies[0].insert("session_id", "s1");
            d.sessions["s1"].copyRemovedAt = QDateTime::currentDateTimeUtc().addDays(-1);
            d.restoreDeferred = true;
        });
        QVERIFY(env.connected());
        CopiesController *c = env.controller.copies(); // the card was never opened
        c->restoreFor("s1");
        QTRY_COMPARE(env.daemon.copyRestores.size(), 1);
        env.server.dropClients();
        QTRY_VERIFY(text(c->bar("s1"), "problem").contains("read again"));
        QTRY_COMPARE(env.server.countOf("copies.list"), 2);
        env.server.dropClients(); // nothing is open any more: a later reconnect reads nothing
        QTRY_VERIFY(env.controller.connectionState() != "connected");
        QTRY_COMPARE(env.controller.connectionState(), QString("connected"));
        QTest::qWait(150);
        QCOMPARE(env.server.countOf("copies.list"), 2);
    }

    void freeingACopyThatCanNoLongerGoSaysSo()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        env.daemon.copies[0].insert("removable", false); // changed while its menu was open
        env.daemon.pushCopies();
        QTRY_VERIFY(!row(c, "a").value("removable").toBool());
        c->askFree("a");
        QVERIFY(c->confirmation().isEmpty());
        QCOMPARE(text(view(c), "notice"), QString("Nothing of that can be freed now. The list shows why."));
    }

    void aBuildNameIsAddedToTheOnesTheProjectHas()
    {
        CoreEnv env([](FakeDaemon &d) {
            d.seedCopies();
            d.buildNames = {{"/home/sam/IdeaProjects/infra", QJsonArray{"cache"}}};
        });
        QVERIFY(env.connected());
        CopiesController *c = opened(env);
        c->countAsBuild(".idea", "/home/sam/IdeaProjects/infra");
        c->countAsBuild("tmp", "/home/sam/IdeaProjects/infra"); // before the first is answered
        QTRY_COMPARE(env.daemon.copyNames.size(), 2);
        QCOMPARE(env.daemon.copyNames[1].value("names").toArray(), (QJsonArray{".idea", "cache", "tmp"}));
    }
};

QTEST_MAIN(TstCopies)
#include "tst_copies.moc"
