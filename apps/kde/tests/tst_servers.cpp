// The servers of an agent (docs/api.md, "Servers"): what is read, what is sent and what is shown of each.
#include <QSignalSpy>

#include "coreenv.h"
#include "models/servers.h"

using namespace sy;

static QStringList g_logged;
static QtMessageHandler g_before = nullptr;
static void keep(QtMsgType type, const QMessageLogContext &context, const QString &message)
{
    g_logged << message;
    if (g_before) g_before(type, context, message);
}

class TstServers : public QObject {
    Q_OBJECT
    struct Env {
        CoreEnv env;
        ServersController *servers;
        explicit Env(const std::function<void(FakeDaemon &)> &more = {})
            : env([more](FakeDaemon &d) {
                  d.seedServers();
                  if (more) more(d);
              }),
              servers(env.controller.servers())
        {
            QVERIFY(env.connected());
        }
        void show(int rows = 4)
        {
            servers->showFor("s3", true);
            QTRY_COMPARE(servers->rows()->rowCount(), rows);
        }
        QVariantMap row(const QString &id) const { return servers->rows()->at(servers->rows()->rowOf(id)); }
        QString text(const QString &id, const char *key) const { return row(id).value(key).toString(); }
        static QVariantMap form(const QString &name, const QString &auth = "password", const QString &protocol = "ssh")
        {
            return {{"name", name}, {"protocol", protocol}, {"address", "db2.example"}, {"port", ""}, {"user", ""}, {"auth", auth}, {"keyFile", "~/.ssh/id_deploy"}};
        }
    };

private slots:
    void initTestCase() { g_before = qInstallMessageHandler(keep); }
    void cleanupTestCase() { qInstallMessageHandler(g_before); }

    void nothingIsAskedBeforeSomebodyLooks()
    {
        Env e;
        QVERIFY(e.servers->supported());
        QTest::qWait(100);
        QCOMPARE(e.env.server.countOf("servers.list"), 0);
        e.show();
        e.servers->showFor("s3", false);
        e.env.daemon.serversChanged("s3");
        QTest::qWait(100);
        QCOMPARE(e.env.server.countOf("servers.list"), 1);
    }

    void withoutTheCapabilityThereIsNone()
    {
        CoreEnv env;
        QVERIFY(env.connected());
        QVERIFY(!env.controller.servers()->supported());
    }

    void eachRowSaysWhereItGoesAndHowItIs()
    {
        Env e;
        e.show();
        QCOMPARE(e.text("v1", "name"), QString("db1"));
        QCOMPARE(e.text("v1", "protocolLabel"), QString("SSH"));
        QCOMPARE(e.text("v1", "target"), QString("deploy@db1.example"));
        QVERIFY(e.text("v1", "words").startsWith("Ready \u00b7 "));
        QCOMPARE(e.text("v1", "problem"), QString());
        QCOMPARE(e.text("v2", "target"), QString("192.0.2.17, port 2222"));
        QCOMPARE(e.text("v2", "words"), QString("Needs you"));
        QCOMPARE(e.text("v2", "problem"), QString("Check the server's key."));
        QCOMPARE(e.text("v2", "offeredType"), QString("ED25519"));
        QCOMPARE(e.text("v2", "offered"), QString("SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0"));
        QCOMPARE(e.text("v2", "accept"), QString("Accept key"));
        QCOMPARE(e.text("v2", "accepted"), QString());
        QCOMPARE(e.text("v3", "protocolLabel"), QString("RDP"));
        QCOMPARE(e.text("v3", "target"), QString("CORP\\sam@win1.example"));
        QVERIFY(e.row("v3").value("rdp").toBool() && e.row("v3").value("known").toBool());
        QCOMPARE(e.text("v3", "offered"), QString()); // accepted: nothing to compare
        QCOMPARE(e.text("v4", "problem"), QString("The server refused the password."));
        QCOMPARE(e.servers->view().value("secretStore").toString(), QString("KWallet"));
        QVERIFY(e.servers->view().value("usable").toBool());
        QVERIFY(e.servers->view().value("hasRdpProgram").toBool());
    }

    void aChangedKeyShowsTheOldAndTheNewOne()
    {
        Env e([](FakeDaemon &d) {
            d.setServer("s3", "v1", {{"host_key", QJsonObject{{"state", "changed"}, {"accepted", QJsonObject{{"key_type", "ssh-rsa"}, {"fingerprint", "SHA256:old"}}},
                                                                {"offered", QJsonObject{{"key_type", "ecdsa-sha2-nistp256"}, {"fingerprint", "SHA256:new"}}}}},
                                     {"state", "needs_you"}, {"problem", QJsonObject{{"kind", "host_key_changed"}, {"text", "The server's key has changed."}}}});
            d.setServer("s3", "v3", {{"host_key", QJsonObject{{"state", "offered"}, {"offered", QJsonObject{{"key_type", "x509"}, {"fingerprint", "AA:BB"}}}}}});
        });
        e.show();
        QCOMPARE(e.text("v1", "accepted"), QString("SHA256:old"));
        QCOMPARE(e.text("v1", "acceptedType"), QString("RSA"));
        QCOMPARE(e.text("v1", "offered"), QString("SHA256:new"));
        QCOMPARE(e.text("v1", "offeredType"), QString("ECDSA"));
        QCOMPARE(e.text("v1", "accept"), QString("Accept the new key"));
        QVERIFY(e.row("v1").value("keyChanged").toBool());
        QCOMPARE(e.text("v3", "offeredType"), QString("Certificate"));
        QCOMPARE(e.text("v3", "accept"), QString("Accept certificate"));
    }

    void whatTheAppDoesNotKnowIsShownInItsOwnWords()
    {
        Env e([](FakeDaemon &d) {
            d.setServer("s3", "v1", {{"protocol", "winrm"}, {"state", "sleeping"}, {"problem", QJsonObject{{"kind", "moon"}, {"text", "Wait for night."}}}});
        });
        e.show();
        QCOMPARE(e.text("v1", "protocolLabel"), QString("winrm"));
        QVERIFY(!e.row("v1").value("known").toBool());
        QCOMPARE(e.text("v1", "words"), QString("sleeping"));
        QCOMPARE(e.text("v1", "problem"), QString("Wait for night."));
    }

    void theFormSendsExactlyTheFieldsOfAServer()
    {
        Env e;
        e.show();
        QSignalSpy saved(e.servers, &ServersController::saved);
        QVariantMap form = Env::form("  db2  ");
        form["address"] = " db2.example ";
        e.servers->save(form, "", false, false);
        QTRY_COMPARE(saved.size(), 1);
        QCOMPARE(e.env.daemon.serverSaves.last(),
                 (QJsonObject{{"session_id", "s3"}, {"server", QJsonObject{{"name", "db2"}, {"protocol", "ssh"}, {"address", "db2.example"}, {"auth", "password"}}}}));
        form = Env::form("db3", "key_file");
        form["port"] = " 2200 ";
        form["user"] = "deploy";
        e.servers->save(form, " pass phrase ", false, false);
        QTRY_COMPARE(saved.size(), 2);
        QCOMPARE(e.env.daemon.serverSaves.last(),
                 (QJsonObject{{"session_id", "s3"}, {"secret", " pass phrase "},
                              {"server", QJsonObject{{"name", "db3"}, {"protocol", "ssh"}, {"address", "db2.example"}, {"port", 2200}, {"user", "deploy"}, {"auth", "key_file"}, {"key_file", "~/.ssh/id_deploy"}}}}));
        // A way of signing in that takes no password sends none, and no path of a key.
        form = Env::form("db4", "own");
        form["id"] = "v1";
        e.servers->save(form, "typed before the choice", true, false);
        QTRY_COMPARE(saved.size(), 3);
        QCOMPARE(e.env.daemon.serverSaves.last(),
                 (QJsonObject{{"session_id", "s3"}, {"server", QJsonObject{{"id", "v1"}, {"name", "db4"}, {"protocol", "ssh"}, {"address", "db2.example"}, {"auth", "own"}}}}));
        form = Env::form("db1");
        form["id"] = "v4";
        e.servers->save(form, "", true, false);
        QTRY_COMPARE(saved.size(), 4);
        QCOMPARE(e.env.daemon.serverSaves.last().value("forget_secret").toBool(), true);
        QVERIFY(!e.env.daemon.serverSaves.last().contains("secret"));
        QCOMPARE(e.env.server.countOf("servers.try"), 0);
        // Nothing of the secret is logged, and none is in what the app holds of a server.
        for (const QString &line : std::as_const(g_logged)) QVERIFY(!line.contains("pass phrase"));
        for (int i = 0; i < e.servers->rows()->rowCount(); ++i)
            for (const QVariant &value : e.servers->rows()->at(i).values()) QVERIFY(!value.toString().contains("pass phrase"));
    }

    void aPortThatIsNoNumberIsNotSent()
    {
        Env e;
        e.show();
        QSignalSpy refused(e.servers, &ServersController::refused);
        for (const QString &port : {"ssh", "0", "65536", "22a"}) {
            QVariantMap form = Env::form("db2");
            form["port"] = port;
            e.servers->save(form, "", false, false);
            QCOMPARE(refused.takeFirst().at(0).toString(), QString("port"));
        }
        QCOMPARE(e.env.server.countOf("servers.save"), 0);
    }

    void aRefusalNamesItsField_data()
    {
        QTest::addColumn<QString>("named");
        QTest::addColumn<QString>("field");
        for (const char *name : {"name", "protocol", "address", "port", "user", "auth", "secret"}) QTest::newRow(name) << name << name;
        QTest::newRow("key file") << "key_file" << "keyFile";
        QTest::newRow("none") << "" << "";
        QTest::newRow("one of a newer Core") << "colour" << "";
    }
    void aRefusalNamesItsField()
    {
        QFETCH(QString, named);
        QFETCH(QString, field);
        Env e;
        e.show();
        // The words name other fields: they are never guessed from.
        const QString message = "This agent already has a server named db1: the user, the port and the password.";
        e.env.daemon.serverSaveFailure = {-32602, message};
        e.env.daemon.serverSaveField = named;
        QSignalSpy refused(e.servers, &ServersController::refused), saved(e.servers, &ServersController::saved);
        e.servers->save(Env::form("db2"), "", false, true);
        QTRY_COMPARE(refused.size(), 1);
        QCOMPARE(refused.at(0).at(0).toString(), field);
        QCOMPARE(refused.at(0).at(1).toString(), message);
        QCOMPARE(saved.size(), 0);
        QCOMPARE(e.env.server.countOf("servers.try"), 0);
    }

    void saveAndTrySavesThenTries()
    {
        Env e([](FakeDaemon &d) { d.tryDeferred = true; });
        e.show();
        e.servers->save(Env::form("db2"), "x", false, true);
        QTRY_COMPARE(e.env.server.countOf("servers.try"), 1);
        const QString id = e.env.daemon.serverTries.last().value("id").toString();
        QTRY_VERIFY(e.row(id).value("trying").toBool());
        QCOMPARE(e.text(id, "words"), QString("Trying\u2026"));
        e.servers->tryServer(id); // one at a time
        QCOMPARE(e.env.server.countOf("servers.try"), 1);
        e.env.daemon.setServer("s3", id, {{"state", "ready"}});
        QVERIFY(e.env.server.release("servers.try", FakeReply::ok(e.env.daemon.serverLists.value("s3"))));
        QTRY_VERIFY(!e.row(id).value("trying").toBool());
        QVERIFY(e.text(id, "words").startsWith("Ready"));
    }

    void aTryThatIsRefusedSaysSoOnItsRow()
    {
        Env e([](FakeDaemon &d) { d.serverTryFailure = {-32005, "Start the agent to try the connection."}; });
        e.show();
        e.servers->tryServer("v4");
        QTRY_COMPARE(e.text("v4", "note"), QString("Start the agent to try the connection."));
        QVERIFY(!e.row("v4").value("trying").toBool());
        QCOMPARE(e.text("v1", "note"), QString());
    }

    void acceptingSendsTheFingerprintThatWasShown()
    {
        Env e;
        e.show();
        e.servers->acceptKey("v2", "SHA256:another");
        QTRY_COMPARE(e.text("v2", "note"), QString("The server shows another key now."));
        QTRY_COMPARE(e.env.server.countOf("servers.list"), 2); // the new one is read
        e.servers->acceptKey("v2", e.text("v2", "offered"));
        QTRY_COMPARE(e.text("v2", "offered"), QString());
        QCOMPARE(e.env.daemon.serverAccepts.last(),
                 (QJsonObject{{"session_id", "s3"}, {"id", "v2"}, {"fingerprint", "SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0"}}));
        QCOMPARE(e.text("v2", "note"), QString());
    }

    void removingTakesTheRow()
    {
        Env e;
        e.show();
        e.servers->remove("v4");
        QTRY_COMPARE(e.servers->rows()->rowCount(), 3);
        QCOMPARE(e.env.daemon.serverRemovals.last(), (QJsonObject{{"session_id", "s3"}, {"id", "v4"}}));
    }

    void onlyItsOwnAgentsChangesAreRead()
    {
        Env e;
        e.show();
        e.env.daemon.serversChanged("s4");
        QTest::qWait(100);
        QCOMPARE(e.env.server.countOf("servers.list"), 1);
        e.env.daemon.setServer("s3", "v1", {{"name", "db9"}});
        e.env.daemon.serversChanged("s3");
        QTRY_COMPARE(e.text("v1", "name"), QString("db9"));
        e.servers->showFor("s4", true);
        QCOMPARE(e.servers->rows()->rowCount(), 0); // never another agent's list
        QTRY_VERIFY(e.servers->view().value("loaded").toBool());
    }

    void openRunsWhatCoreSaysAndShowsItsLine()
    {
        Env e;
        e.show();
        QTemporaryDir dir;
        const QString ran = dir.filePath("ran");
        e.env.daemon.serverOpenArgv = {"sh", "-c", "printf %s \"$1\" > \"$2\"", "yard", "a b; c", ran};
        e.servers->open("v3");
        QTRY_VERIFY(QFile::exists(ran));
        QTest::qWait(200);
        QCOMPARE(e.env.daemon.serverOpens.last(), (QJsonObject{{"session_id", "s3"}, {"id", "v3"}}));
        QFile file(ran);
        QVERIFY(file.open(QIODevice::ReadOnly));
        QCOMPARE(file.readAll(), QByteArray("a b; c")); // one argument, no shell of ours
        QCOMPARE(e.text("v3", "note"), QString());
        e.env.daemon.serverOpenArgv = {"sh", "-c", "echo chatter >&2; echo 'yard: the certificate has changed.' >&2; exit 1"};
        e.servers->open("v3");
        QTRY_COMPARE(e.text("v3", "note"), QString("yard: the certificate has changed."));
        e.env.daemon.serverOpenArgv = {"/no/such/yard"};
        e.servers->open("v3");
        QTRY_VERIFY(e.text("v3", "note").startsWith("Could not run /no/such/yard"));
        e.env.daemon.serverOpenFailure = {-32005, "No RDP program was found. Install FreeRDP."};
        e.servers->open("v3");
        QTRY_COMPARE(e.text("v3", "note"), QString("No RDP program was found. Install FreeRDP."));
    }

    void anEndedOpenProgramDoesNotHoldTheApp()
    {
        auto *e = new Env;
        e->show();
        e->env.daemon.serverOpenArgv = {"sleep", "3"};
        e->servers->open("v3");
        QTRY_COMPARE(e->env.server.countOf("servers.open"), 1);
        QTest::qWait(200);
        QElapsedTimer time;
        time.start();
        delete e; // the desktop stays open; quitting does not wait for it
        QVERIFY(time.elapsed() < 2000);
    }

    void aNoticeOfAServerIsKnown()
    {
        const auto notice = Event::fromJson(QJsonObject{{"type", "notice"}, {"data", QJsonObject{{"kind", "server_needs_you"}, {"title", "T"}, {"body", "B"}, {"session_id", "s3"}}}});
        QVERIFY(notice);
        QCOMPARE(toWire(notice->noticeKind), QString("server_needs_you"));
    }
};

QTEST_MAIN(TstServers)
#include "tst_servers.moc"
