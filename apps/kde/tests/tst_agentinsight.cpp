// The instruments on agents (spec 0.1.15): read only while looked at, "not known" where Core left a figure out,
// names of variables only, Stop on one row, and a bundle told to its agent without Return.
#include <QClipboard>
#include <QJsonDocument>
#include <QMimeData>

#include "coreenv.h"
#include "models/attachments.h"
#include "models/instruments.h"
#include "stubterminals.h"

using namespace sy;

class TstAgentInsight : public QObject {
    Q_OBJECT
    static void seed(FakeDaemon &d) { d.seedInsight(); }
    static QStringList ids(ListInstrument *c)
    {
        QStringList out;
        for (int i = 0; i < c->rowIds()->rowCount(); ++i) out << c->rowIds()->index(i, 0).data(Qt::UserRole).toString();
        return out;
    }
    static QString all(const QVariant &v) { return QString::fromUtf8(QJsonDocument::fromVariant(v).toJson(QJsonDocument::Compact)); }
    static QString rows(ListInstrument *c)
    {
        QVariantList out;
        for (const QString &id : ids(c)) out << c->item(id);
        return all(out);
    }
    static QString text(const QVariantMap &m, const char *key) { return m.value(key).toString(); }

private slots:
    void anOlderCoreIsAskedNothing()
    {
        CoreEnv env;
        QVERIFY(env.connected());
        AppController &app = env.controller;
        app.branches()->setShown(true);
        app.running()->setShown(true);
        app.files()->showFor("s1", true);
        app.toolbox()->showFor("s1", true);
        app.account()->showFor("s1", true);
        app.account()->previewFor("/r", "local");
        app.bundles()->showFor("s1", true);
        QTest::qWait(100);
        QVERIFY(!app.branches()->supported() && !app.running()->supported() && !app.files()->supported());
        QVERIFY(!app.toolbox()->supported() && !app.account()->supported() && !app.bundles()->supported());
        for (const char *method : {"branches.list", "running.list", "sessions.files", "sessions.toolbox", "sessions.account",
                                   "accounts.preview", "bundles.list"})
            QCOMPARE(env.server.countOf(method), 0);
    }

    void branchesAreReadOnlyWhileShownAndSayWhatIsNotKnown()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        BranchesController *c = env.controller.branches();
        QCOMPARE(env.server.countOf("branches.list"), 0);
        c->setShown(true);
        QTRY_VERIFY(c->view().value("loaded").toBool());
        const QString shop = "row:|/home/sam/code/shop|";
        const QVariantMap checkout = c->item(shop + "s1"), search = c->item(shop + "s3"), slow = c->item(shop + "s2");
        QCOMPARE(text(checkout, "base"), QString("4 ahead, 12 behind"));
        QCOMPARE(text(checkout, "remote"), QString("2 not pushed"));
        QCOMPARE(text(checkout, "changes"), QString("3 changed, 1 new"));
        QCOMPARE(text(search, "base"), QString("not known"));
        QCOMPARE(text(search, "remote"), QString("not pushed at all"));
        QCOMPARE(text(search, "inProgress"), QString("a rebase is not finished"));
        QVERIFY(all(search.value("notes")).contains("same branch"));
        QVERIFY(all(search.value("notes")).contains("already merged"));
        for (const char *key : {"branch", "base", "remote", "changes"}) QVERIFY2(text(slow, key).contains("not known"), key);
        QVERIFY(!rows(c).contains("0 ahead"));
        QVERIFY(text(c->view(), "notListed").contains("old-box"));
        // What needs the owner stands first; a heading sorts by its column.
        QVERIFY(ids(c).indexOf(shop + "s3") < ids(c).indexOf(shop + "s2"));
        c->setSort("agent");
        QCOMPARE(ids(c).size(), 5);
        env.server.pushEvent({{"type", "branches_changed"}, {"data", QJsonObject()}});
        QTRY_COMPARE(env.server.countOf("branches.list"), 2);
        c->fetch("repo:|/home/sam/code/shop");
        QTRY_COMPARE(env.daemon.fetches.size(), 1);
        QCOMPARE(env.daemon.fetches[0].value("repo").toString(), QString("/home/sam/code/shop"));
        c->setShown(false);
        env.server.pushEvent({{"type", "branches_changed"}, {"data", QJsonObject()}});
        QTest::qWait(150);
        QCOMPARE(env.server.countOf("branches.list"), 2);
    }

    void stopEndsThatRowOnlyAndARowThatHadEndedSaysSo()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        RunningController *c = env.controller.running();
        c->setShown(true);
        QTRY_COMPARE(ids(c).size(), 3);
        const QString node = "local:4021:1735030000", python = "build-box:881:1735020000";
        QVERIFY(all(c->item(node)).contains("2 processes below it will go on"));
        QCOMPARE(text(c->item(node).value("urls").toList().value(0).toMap(), "url"), QString("http://127.0.0.1:5173"));
        // A host's server cannot be opened from here; it listens on every address.
        QVERIFY(c->item(python).value("urls").toList().isEmpty()); // a host's port is not reached from here
        QVERIFY(all(c->item(python)).contains("reachable from the network"));
        QVERIFY(all(c->item(python)).contains("memory not known"));
        QVERIFY(c->item(python).value("canForce").toBool());
        env.daemon.stopDeferred = true;
        c->stop(node);
        QTRY_COMPARE(env.daemon.stops.size(), 1);
        QCOMPARE(env.daemon.stops[0].value("id").toString(), node);
        QVERIFY(c->item(node).value("stopping").toBool());
        QVERIFY(!c->item(python).value("stopping").toBool());
        env.server.release("running.stop", FakeReply::error(-32001, "It already ended."));
        QTRY_COMPARE(text(c->item(node), "problem"), QString("It already ended."));
        env.daemon.stopDeferred = false;
        c->stop(python, true);
        QTRY_COMPARE(env.daemon.stops.size(), 2);
        QVERIFY(env.daemon.stops[1].value("force").toBool());
        QTRY_VERIFY(!ids(c).contains(python));
    }

    void filesAreAskedAsChosenAndCodexReadsAreNotKnown()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        env.daemon.seenFiles.insert("never_known", true); // the fixture says it is not
        FilesController *c = env.controller.files();
        c->showFor("s1", true);
        QTRY_VERIFY(ids(c).contains("read:src/pay.rs"));
        QVERIFY(all(c->item("changed:Cargo.lock")).contains("changed by a command"));
        QVERIFY(c->item("read:/etc/hosts").value("outside").toBool());
        QVERIFY(c->item("never:src/refund.rs").value("canTell").toBool());
        QVERIFY(rows(c).contains("Reads through shell commands are not seen."));
        c->setAgainst("all");
        c->setQuery("pay");
        QTRY_VERIFY(!env.daemon.fileAsks.isEmpty() && env.daemon.fileAsks.last().value("query").toString() == "pay");
        QCOMPARE(env.daemon.fileAsks.last().value("against").toString(), QString("all"));
        env.daemon.seenFiles.insert("reads_known", false);
        env.daemon.seenFiles.insert("tool", "codex");
        env.daemon.seenFiles.insert("read", QJsonArray());
        c->reload();
        QTRY_VERIFY(rows(c).contains("Codex reads through shell commands; Switchyard cannot see which files."));
    }

    void variablesCarryNamesOnlyAndDifferencesAreSaid()
    {
        CoreEnv env([](FakeDaemon &d) {
            d.seedInsight();
            QJsonArray variables = d.toolbox.value("variables").toArray();
            variables << QJsonObject{{"name", "API_TOKEN"}, {"value", "s3cr3t-value"}, {"source", "credential ci"}};
            d.toolbox.insert("variables", variables);
        });
        QVERIFY(env.connected());
        ToolboxController *c = env.controller.toolbox();
        c->showFor("s1", true);
        QTRY_COMPARE(text(c->view(), "state"), QString("ready"));
        QVERIFY(!all(c->view()).contains("s3cr3t-value"));
        const QString view = all(c->view());
        for (const char *said : {"other version", "the agent does not find it", "no answer in 5 seconds", "only the agent has it"})
            QVERIFY2(view.contains(said), said);
        QVERIFY(c->view().value("canRefreshPath").toBool());
        c->refreshPath();
        QTRY_COMPARE(env.daemon.pathRefreshes.size(), 1);
        env.server.pushEvent({{"type", "toolbox_changed"}, {"data", QJsonObject{{"session_id", "s1"}}}});
        QTRY_COMPARE(env.server.countOf("sessions.toolbox"), 2);
        c->lookAgain();
        QTRY_VERIFY(env.daemon.toolboxAsks.last().value("refresh").toBool());
    }

    void anAccountTakesTheOwnersNameAndAnExpiredLoginIsSaid()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        AccountController *c = env.controller.account();
        const QVariantList owned{QVariantMap{{"kind", "aws_account"}, {"value", "123456789012"}, {"name", "production"}, {"colour", "red"}}};
        const QVariantList marks = c->marks(env.daemon.account.toVariantMap(), owned);
        QCOMPARE(text(marks.value(0).toMap(), "name"), QString("production"));
        QCOMPARE(text(marks.value(0).toMap(), "colour"), QString("red"));
        QVERIFY(all(marks).contains("staging"));
        env.daemon.account.insert("aws", QJsonObject{{"state", "expired"}, {"profile", "ops"}});
        c->showFor("s1", true);
        QTRY_VERIFY(all(c->view()).contains("aws sso login --profile ops"));
        QVERIFY(!env.daemon.accountAsks.last().value("ask_aws").toBool());
        c->lookAgain();
        QTRY_VERIFY(env.daemon.accountAsks.last().value("ask_aws").toBool());
        c->previewFor("/home/sam/code/shop", "local");
        QTRY_COMPARE(env.daemon.previewAsks.size(), 1);
        QVERIFY(!env.daemon.previewAsks[0].value("ask_aws").toBool());
    }

    // A server on a host is reached through a tunnel; one of this computer opens as it is.
    void aServerOnAHostCanBeOpenedHere()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        RunningController *c = env.controller.running();
        c->setShown(true);
        QTRY_COMPARE(ids(c).size(), 3);
        QCOMPARE(c->item("local:4021:1735030000").value("here").toList().size(), 0);
        const QVariantMap here = c->item("build-box:881:1735020000").value("here").toList().value(0).toMap();
        QCOMPARE(here.value("port").toInt(), 8000);
        QCOMPARE(here.value("target").toString(), QString("127.0.0.1"));
    }

    void textFilesOfABundleAndOfTheFolderCanBeRead()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        const QString folder = env.daemon.sessions.value("s1").path;
        BundlesController *b = env.controller.bundles();
        b->showFor("s1", true);
        QTRY_COMPARE(ids(b).size(), 4);
        QCOMPARE(b->item("b1").value("errorReads").toStringList(), QStringList{folder + "/.switchyard/bundles/support-bundle/var/log/api.log"});
        QCOMPARE(b->item("b1").value("largestReads").toStringList(), b->item("b1").value("errorReads").toStringList());
        FilesController *f = env.controller.files();
        f->showFor("s1", true);
        QTRY_VERIFY(ids(f).contains("read:src/pay.rs"));
        QCOMPARE(f->item("read:src/pay.rs").value("read").toString(), folder + "/src/pay.rs");
        QCOMPARE(f->item("read:/etc/hosts").value("read").toString(), QString("/etc/hosts"));
        QCOMPARE(readablePath(folder, "shots/a.png"), QString());
    }

    void aBundleIsShownAndToldToItsAgentWithoutReturn()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        BundlesController *c = env.controller.bundles();
        StubTerminals terminals;
        c->setTerminals(&terminals);
        c->showFor("s3", true);
        QTRY_COMPARE(ids(c).size(), 4);
        const QString ready = all(c->item("b1"));
        for (const char *said : {"would leave the folder", "../out.txt", "a link", "412 entries were not unpacked", "1,900 of 3,000"})
            QVERIFY2(ready.contains(said), said);
        QVERIFY(all(c->item("b3")).contains("cannot unpack a .7z"));
        QVERIFY(c->item("b2").value("canCancel").toBool());
        c->add("s3", "/tmp/sy/support.tar.gz");
        QTRY_VERIFY(ids(c).contains("new"));
        QCOMPARE(terminals.typed.size(), 0); // still unpacking: the paths are not there yet
        env.daemon.pushBundle("s3", {{"id", "new"}, {"name", "support"}, {"path", "p"}, {"state", "ready"}, {"files", 3}, {"bytes", 30}});
        QTRY_COMPARE(terminals.typed.size(), 1);
        QCOMPARE(terminals.typed[0].first, QString("s3"));
        QVERIFY(terminals.typed[0].second.endsWith("\x1b[201~")); // no Return after it
        c->tell("b1"); // the card's own button
        QTRY_COMPARE(terminals.typed.size(), 2);
        c->remove("new");
        QTRY_VERIFY(!ids(c).contains("new"));
    }

    void aPanelIsNotReadAgainWhileNothingChanges()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        AppController &app = env.controller;
        for (int i = 0; i < 3; ++i) {
            app.files()->showFor("s1", true);
            app.toolbox()->showFor("s1", true);
            app.account()->showFor("s1", true);
            app.bundles()->showFor("s1", true);
        }
        QTRY_VERIFY(app.files()->view().value("loaded").toBool());
        QTRY_COMPARE(text(app.toolbox()->view(), "state"), QString("ready"));
        for (const char *method : {"sessions.files", "sessions.toolbox", "sessions.account", "bundles.list"})
            QCOMPARE(env.server.countOf(method), 1);
        // What differs stands first.
        const QVariantList tools = app.toolbox()->view().value("tools").toList();
        QCOMPARE(text(tools.value(0).toMap(), "name"), QString("node"));
        QCOMPARE(text(tools.value(3).toMap(), "name"), QString("git"));
    }

    void aServerOfAnEndedAgentNamesIt()
    {
        CoreEnv env([](FakeDaemon &d) {
            d.seedInsight();
            auto row = [](const char *id, const QJsonObject &more) {
                QJsonObject o{{"id", id}, {"kind", "process"}, {"name", "node"}, {"ports", QJsonArray()}, {"by", "mark"}, {"session_id", "s-old"}};
                for (auto it = more.begin(); it != more.end(); ++it) o.insert(it.key(), it.value());
                return o;
            };
            d.running = QJsonObject{{"rows", QJsonArray{
                row("named", {{"session_name", "Retry sketch"}, {"session_state", "done"}, {"ended_at", "2026-12-23T12:00:00Z"}}),
                row("undated", {{"session_name", "Retry sketch"}, {"session_state", "done"}, {"ended_at", "not a time"}}),
                row("nameless", {{"ended_at", ""}})}}};
        });
        QVERIFY(env.connected());
        RunningController *c = env.controller.running();
        c->setShown(true);
        QTRY_COMPARE(ids(c).size(), 3);
        QCOMPARE(text(c->item("named"), "owner"), QString("Retry sketch, ended on 23 Dec"));
        QCOMPARE(text(c->item("undated"), "owner"), QString("Retry sketch, ended"));
        QCOMPARE(text(c->item("nameless"), "owner"), QString("an agent that ended"));
    }

    void aProblemOfTheBundlesGoesWithTheNextSuccessAndWithTheAgent()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        BundlesController *c = env.controller.bundles();
        c->showFor("s3", true);
        QTRY_COMPARE(ids(c).size(), 4);
        env.daemon.bundleFailure = qMakePair(-32602, QString("not enough disk"));
        c->add("s3", "/tmp/sy/a.zip");
        QTRY_COMPARE(text(c->view(), "problem"), QString("not enough disk"));
        c->remove("b4");
        QTRY_COMPARE(text(c->view(), "problem"), QString());
        c->add("s3", "/tmp/sy/a.zip");
        QTRY_COMPARE(text(c->view(), "problem"), QString("not enough disk"));
        c->showFor("s1", true);
        c->showFor("s3", true);
        QCOMPARE(text(c->view(), "problem"), QString());
    }

    void aBundleThatFinishedBeforeItsAnswerIsStillToldAndStaysFinished_data()
    {
        QTest::addColumn<bool>("fromTicket");
        QTest::newRow("a path") << false;
        QTest::newRow("a ticket's file") << true;
    }
    void aBundleThatFinishedBeforeItsAnswerIsStillToldAndStaysFinished()
    {
        QFETCH(bool, fromTicket);
        CoreEnv env(seed);
        QVERIFY(env.connected());
        BundlesController *c = env.controller.bundles();
        StubTerminals terminals;
        c->setTerminals(&terminals);
        c->showFor("s3", true);
        QTRY_COMPARE(ids(c).size(), 4);
        env.daemon.bundleDeferred = true;
        const char *method = fromTicket ? "bundles.from_ticket" : "bundles.add";
        if (fromTicket) c->fromTicket("s3", "i1", "1");
        else c->add("s3", "/tmp/sy/a.zip");
        QTRY_COMPARE(env.daemon.bundleAdds.size(), 1);
        QJsonObject b{{"id", "early"}, {"name", "early"}, {"path", "p"}, {"state", "ready"}, {"files", 1}, {"bytes", 1}};
        env.daemon.pushBundle("s3", b);
        QTRY_VERIFY(ids(c).contains("early"));
        b.insert("state", "unpacking");
        env.server.release(method, FakeReply::ok(b));
        QTRY_COMPARE(terminals.typed.size(), 1);
        QCOMPARE(text(c->item("early"), "state"), QString("ready"));
    }

    void awsSaysWhenItWasAskedAndWhatCannotBeToldIsNotKnown()
    {
        CoreEnv env([](FakeDaemon &d) {
            d.seedInsight();
            QJsonObject aws = d.account.value("aws").toObject();
            aws.insert("asked_at", "2026-12-23T09:12:00Z");
            d.account.insert("aws", aws);
            d.seenFiles.insert("never_known", false);
            d.seenFiles.insert("never", QJsonArray());
            d.seenFiles.insert("never_total", 0);
            d.seenFiles.insert("notes", QJsonArray{"The kept list was set aside."});
        });
        QVERIFY(env.connected());
        AppController &app = env.controller;
        app.account()->showFor("s1", true);
        QTRY_VERIFY(app.account()->view().value("loaded").toBool());
        const QString line = text(app.account()->view().value("lines").toList().value(0).toMap(), "text");
        QVERIFY2(line.contains("asked at 23 Dec"), qPrintable(line));
        FilesController *files = app.files();
        files->showFor("s1", true);
        QTRY_VERIFY(files->view().value("loaded").toBool());
        QCOMPARE(text(files->item("head:never"), "title"), QString("Never opened"));
        QCOMPARE(text(files->item("note:none-never"), "text"), QString("Not known."));
        QCOMPARE(text(files->item("note:note0"), "text"), QString("The kept list was set aside."));
    }

    void aReadyThatWasMissedIsToldAfterTheReconnect()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        BundlesController *c = env.controller.bundles();
        StubTerminals terminals;
        c->setTerminals(&terminals);
        c->showFor("s3", true);
        QTRY_COMPARE(ids(c).size(), 4);
        c->add("s3", "/tmp/sy/a.zip");
        QTRY_VERIFY(ids(c).contains("new"));
        c->showFor("s3", false); // the panel is closed
        for (QJsonObject &b : env.daemon.bundles)
            if (b.value("id") == "new") b.insert("state", "ready"); // and its event is lost
        env.server.dropClients();
        QTRY_COMPARE(terminals.typed.size(), 1);
        env.server.dropClients();
        QVERIFY(env.connected());
        QTest::qWait(300);
        QCOMPARE(terminals.typed.size(), 1); // once
    }

    void rowsOfLeftRunningDoNotMoveUnderThePointer()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        RunningController *c = env.controller.running();
        c->setShown(true);
        QTRY_VERIFY(ids(c).size() >= 3);
        const QStringList before = ids(c);
        c->setHeld(true);
        QJsonArray rows = env.daemon.running.value("rows").toArray(), changed;
        for (int i = rows.size() - 1; i > 0; --i) changed << rows.at(i); // turned round, the first one gone
        QJsonObject fresh = rows.at(1).toObject();
        fresh.insert("id", "fresh");
        changed.prepend(fresh);
        env.daemon.running.insert("rows", changed);
        c->reload();
        QTRY_VERIFY(ids(c).contains("fresh"));
        QCOMPARE(ids(c), before + QStringList{"fresh"});
        QVERIFY(c->item(before.first()).value("ended").toBool());
        c->setHeld(false);
        QCOMPARE(ids(c).first(), QString("fresh"));
        QVERIFY(!ids(c).contains(before.first()));
    }

    void aBundleCardSaysWhatWasNotFoundOrNotCounted()
    {
        CoreEnv env([](FakeDaemon &d) {
            d.seedInsight();
            d.bundles = {QJsonObject{{"id", "none"}, {"name", "none"}, {"path", "p/none"}, {"state", "ready"}, {"files", 3}, {"bytes", 3},
                                     {"notes", QJsonArray{"No times were recognised in the files."}}},
                         QJsonObject{{"id", "uncounted"}, {"name", "u"}, {"path", "p/u"}, {"state", "ready"}, {"files", 3}, {"bytes", 3},
                                     {"counted", QJsonObject{{"done", 0}, {"total", 3}}}}};
        });
        QVERIFY(env.connected());
        BundlesController *c = env.controller.bundles();
        c->showFor("s3", true);
        QTRY_COMPARE(ids(c).size(), 2);
        QCOMPARE(text(c->item("none"), "span"), QString("Times in the logs were not recognised."));
        QCOMPARE(text(c->item("none"), "noErrors"), QString("No error lines."));
        QVERIFY(c->item("none").value("notes").toStringList().isEmpty()); // not said twice
        QCOMPARE(text(c->item("uncounted"), "noErrors"), QString("Error lines were not counted."));
        c->copyPath("none");
        QCOMPARE(QGuiApplication::clipboard()->text(), QString("p/none"));
    }

    void aFetchRunsOnceAndSaysWhyItFailedUntilPressedAgain()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        BranchesController *c = env.controller.branches();
        c->setShown(true);
        QTRY_VERIFY(!ids(c).isEmpty());
        const QString repo = ids(c).first();
        int asked = 0;
        env.server.setHandler("branches.fetch", [&](const QJsonObject &) { ++asked; return FakeReply::defer(); });
        c->fetch(repo);
        c->fetch(repo);
        QVERIFY(c->item(repo).value("fetching").toBool());
        QTRY_COMPARE(asked, 1);
        env.server.release("branches.fetch", FakeReply::error(-32005, "the host is not connected"));
        QTRY_COMPARE(text(c->item(repo), "error"), QString("the host is not connected"));
        c->reload();
        QTest::qWait(200);
        QCOMPARE(text(c->item(repo), "error"), QString("the host is not connected"));
        c->fetch(repo);
        QCOMPARE(text(c->item(repo), "error"), QString());
    }

    void theMinuteTickReadsAnewAndAskingAwsIsSaid()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        AccountController *c = env.controller.account();
        c->showFor("s1", true);
        QTRY_COMPARE(env.daemon.accountAsks.size(), 1);
        QTRY_VERIFY(c->view().value("loaded").toBool());
        c->tick();
        QTRY_COMPARE(env.daemon.accountAsks.size(), 2);
        QVERIFY(env.daemon.accountAsks.last().value("refresh").toBool());
        c->lookAgain();
        QVERIFY(c->view().value("askingAws").toBool());
        c->tick(); // it would throw the answer of AWS away
        QTRY_VERIFY(!c->view().value("askingAws").toBool());
        QCOMPARE(env.daemon.accountAsks.size(), 3);
    }

    void eachPortOpensAtItsOwnAddress()
    {
        CoreEnv env([](FakeDaemon &d) {
            d.seedInsight();
            auto port = [](int n, const char *a) { return QJsonObject{{"port", n}, {"address", a}}; };
            d.running = QJsonObject{{"rows", QJsonArray{QJsonObject{{"id", "p"}, {"kind", "process"}, {"name", "node"}, {"by", "mark"},
                {"ports", QJsonArray{port(5173, "127.0.0.1"), port(8000, "0.0.0.0"), port(9000, "::1"), port(3000, "192.168.1.5")}}}}}};
        });
        QVERIFY(env.connected());
        RunningController *c = env.controller.running();
        c->setShown(true);
        QTRY_COMPARE(ids(c).size(), 1);
        QStringList urls;
        for (const QVariant &u : c->item("p").value("urls").toList()) urls << u.toMap().value("url").toString();
        QCOMPARE(urls, (QStringList{"http://127.0.0.1:5173", "http://localhost:8000", "http://[::1]:9000", "http://192.168.1.5:3000"}));
    }

    void branchesNotReadYetAreNotNoBranches()
    {
        CoreEnv env([](FakeDaemon &d) {
            d.seedInsight();
            d.branches = QJsonObject{{"repos", QJsonArray()}, {"reading", true}};
        });
        QVERIFY(env.connected());
        BranchesController *c = env.controller.branches();
        c->setShown(true);
        QTRY_COMPARE(env.server.countOf("branches.list"), 1);
        QTest::qWait(200);
        QVERIFY(!c->view().value("loaded").toBool());
        QVERIFY(!c->view().value("empty").toBool());
        env.daemon.branches = QJsonObject{{"repos", QJsonArray()}};
        c->reload();
        QTRY_VERIFY(c->view().value("empty").toBool());
    }

    void tellingOfABundleLeavesAHalfTypedLineAlone()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        BundlesController *c = env.controller.bundles();
        StubTerminals terminals;
        c->setTerminals(&terminals);
        c->showFor("s3", true);
        QTRY_COMPARE(ids(c).size(), 4);
        const QString refused = "There is a line in its terminal. Nothing was sent.";
        terminals.used.inputAt = QDateTime::currentDateTimeUtc();
        c->tell("b1");
        QCOMPARE(text(c->view(), "problem"), refused);
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("bundles.told"), 0);
        terminals.used = {};
        c->tell("b1");
        terminals.used.inputs = 1; // the owner types while Core writes
        QTRY_COMPARE(env.server.countOf("bundles.told"), 1);
        QTRY_COMPARE(text(c->view(), "problem"), refused);
        QVERIFY(terminals.typed.isEmpty());
    }

    void aHostThatAnsweredLaterIsReadWhileTheCardIsShown()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        env.daemon.running.insert("notes", QJsonArray{"build-box has not answered."});
        RunningController *c = env.controller.running();
        c->setShown(true);
        QTRY_COMPARE(c->view().value("notes").toStringList(), QStringList{"build-box has not answered."});
        env.daemon.running.remove("notes");
        env.server.pushEvent({{"type", "running_changed"}, {"data", QJsonObject()}});
        QTRY_VERIFY(c->view().value("notes").toStringList().isEmpty());
        QCOMPARE(env.server.countOf("running.list"), 2);
        c->setShown(false);
        env.server.pushEvent({{"type", "running_changed"}, {"data", QJsonObject()}});
        QTest::qWait(200);
        QCOMPARE(env.server.countOf("running.list"), 2);
    }

    void anArchiveDroppedOnAnAgentIsUnpackedAndNotAttached()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.seedInsight(); });
        QVERIFY(env.connected());
        AttachmentsController *a = env.controller.attachments();
        StubTerminals terminals;
        a->setTerminals(&terminals);
        QMimeData data;
        QTemporaryDir dir;
        QFile archive(dir.filePath("support.tar.gz"));
        QVERIFY(archive.open(QIODevice::WriteOnly) && archive.write("x") == 1);
        archive.close();
        data.setUrls({QUrl::fromLocalFile(archive.fileName())});
        a->give("s3", &data);
        QTRY_COMPARE(env.daemon.bundleAdds.size(), 1);
        QCOMPARE(env.daemon.bundleAdds[0].value("path").toString(), archive.fileName());
        QCOMPARE(env.daemon.attachCalls.size(), 0);
    }

    void archivesGoAsBundlesAndNotAgainstTheLimitOfAttachments()
    {
        for (const char *name : {"a.zip", "a.tar", "a.tar.gz", "a.TGZ", "app.log", "a.log.gz", "core.7z", "a.tar.xz"})
            QVERIFY2(BundlesController::isBundle(name), name);
        for (const char *name : {"a.rar", "a.tbz", "a.txz", "a.bz2", "a.xz", "a.zst", "a.7z", "app.log.1", "/var/x/app.log.2.gz"})
            QVERIFY2(BundlesController::isBundle(name), name);
        for (const char *name : {"a.png", "notes.md", "zip"}) QVERIFY2(!BundlesController::isBundle(name), name);
        QTemporaryDir dir;
        const auto file = [&](const QString &name, qint64 bytes) {
            QFile f(dir.filePath(name));
            if (!f.open(QIODevice::WriteOnly) || !f.resize(bytes)) qFatal("no file");
            return f.fileName();
        };
        const QString archive = file("dump.zip", 30 * 1024 * 1024), picture = file("a.png", 10);
        CoreEnv env(seed);
        std::unique_ptr<AttachmentSet> set(env.controller.attachments()->createSet()); // made before the connection
        QVERIFY(env.connected());
        set->add({archive, picture});
        QCOMPARE(set->bundlePaths(), QStringList{archive});
        QCOMPARE(set->paths(), QStringList{picture});
        QVERIFY(set->files().value(0).toMap().value("problem").toString().isEmpty());
    }
};

QTEST_MAIN(TstAgentInsight)
#include "tst_agentinsight.moc"
