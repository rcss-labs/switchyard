// Tunnels (spec 0.1.19): a local port that reaches a port through a host.
#include <QSignalSpy>

#include "coreenv.h"
#include "models/tunnels.h"
#include "stubterminals.h"

using namespace sy;

class TstTunnels : public QObject {
    Q_OBJECT
    struct Env {
        CoreEnv env;
        TunnelsController *tunnels;
        explicit Env() : env([](FakeDaemon &d) { d.seedTunnels(); }), tunnels(env.controller.tunnels()) { QVERIFY(env.connected()); }
        void show()
        {
            tunnels->setShown(true);
            QTRY_COMPARE(tunnels->rows()->rowCount(), 5);
        }
        QVariantMap row(const QString &id) const { return tunnels->rows()->at(tunnels->rows()->rowOf(id)); }
    };

private slots:
    void eachSaysWhereItGoesAndHowItIs()
    {
        Env e;
        e.show();
        QCOMPARE(e.row("t1").value("route").toString(), QString("127.0.0.1:15432 \u2192 db.internal:5432 through build-box"));
        QVERIFY(e.row("t1").value("words").toString().startsWith("open since "));
        QCOMPARE(e.row("t1").value("under").toString(), QString());
        QVERIFY(!e.row("t1").value("web").toBool());
        QCOMPARE(e.row("t3").value("words").toString(), QString("reconnecting, try 2"));
        QCOMPARE(e.row("t4").value("words").toString(), QString("lost"));
        QVERIFY(e.row("t4").value("under").toString().contains("Operation timed out"));
        // The local port is final only once it is open: until then no address is given.
        QCOMPARE(e.row("t3").value("route").toString(), QString("grafana.internal:443 through gpu-box"));
        QCOMPARE(e.row("t0").value("route").toString(), QString("cache.internal:6379 through build-box"));
        QSignalSpy copied(e.tunnels, &TunnelsController::copyRequested);
        e.tunnels->copy("t3");
        QCOMPARE(copied.size(), 0);
        QVERIFY(e.row("t0").value("earlier").toBool() && e.row("t0").value("first").toBool());
        QCOMPARE(e.tunnels->notes().size(), 1);
    }

    void anOpenRowSaysWhatTheFarEndDidNotTakeAndAWaitingOneSaysForWhat()
    {
        Env e;
        QJsonArray open = e.env.daemon.tunnels.value("open").toArray();
        QJsonObject first = open.at(0).toObject(), third = open.at(2).toObject();
        first.insert("reason", "db.internal:5432 refused the connection at 14:02");
        third.remove("tries");
        open.replace(0, first);
        open.replace(2, third);
        e.env.daemon.tunnels.insert("open", open);
        e.show();
        QCOMPARE(e.row("t1").value("under").toString(), QString("db.internal:5432 refused the connection at 14:02"));
        QCOMPARE(e.row("t3").value("words").toString(), QString("waits for the connection to gpu-box"));
    }

    // One click on a server of a host: the browser opens once the tunnel is open, and only while the owner waits.
    void openHereOpensTheBrowserOnceItIsOpen()
    {
        Env e;
        e.show();
        QSignalSpy link(e.tunnels, &TunnelsController::linkRequested);
        const auto set = [&e](int at, const char *state) {
            QJsonArray open = e.env.daemon.tunnels.value("open").toArray();
            QJsonObject row = open.at(at).toObject();
            row.insert("state", state);
            open.replace(at, row);
            e.env.daemon.tunnels.insert("open", open);
            e.env.daemon.tunnelsChanged();
        };
        e.tunnels->openHere("build-box", "127.0.0.1", 3000); // its tunnel is there already, still connecting
        QTRY_COMPARE(e.env.server.countOf("tunnels.open"), 1);
        QTest::qWait(100);
        QCOMPARE(link.size(), 0);
        set(1, "open");
        QTRY_COMPARE(link.size(), 1);
        QCOMPARE(link.at(0).at(0).toString(), QString("http://127.0.0.1:3000"));
        set(1, "open");
        QTest::qWait(100);
        QCOMPARE(link.size(), 1);
        e.tunnels->openHere("gpu-box", "127.0.0.1", 8080); // lost: it says why
        set(3, "lost");
        QTRY_VERIFY(e.tunnels->problem().contains("Operation timed out"));
        // Leaving the screen ends the wish.
        set(1, "connecting");
        e.tunnels->openHere("build-box", "127.0.0.1", 3000);
        e.tunnels->setShown(false);
        set(1, "open");
        e.tunnels->setShown(true);
        QTest::qWait(150);
        QCOMPARE(link.size(), 1);
    }

    // A database has no page to open: the address is said.
    void openHereOnAPortWithoutAPageSaysTheAddress()
    {
        Env e;
        QJsonArray open = e.env.daemon.tunnels.value("open").toArray();
        QJsonObject first = open.at(0).toObject();
        first.insert("state", "open");
        open.replace(0, first);
        e.env.daemon.tunnels.insert("open", open);
        e.show();
        QSignalSpy link(e.tunnels, &TunnelsController::linkRequested);
        e.tunnels->openHere(first.value("host").toString(), first.value("target_host").toString(), first.value("target_port").toInt());
        QTRY_COMPARE(e.tunnels->said(), QString("Reachable here at 127.0.0.1:15432."));
        QCOMPARE(link.size(), 0);
    }

    // "New tunnel" closes only when Core has taken it.
    void aNewTunnelIsDoneOnlyWhenCoreAnswered()
    {
        Env e;
        e.show();
        QSignalSpy done(e.tunnels, &TunnelsController::opened);
        e.env.daemon.tunnelFailure = {-32005, QStringLiteral("local port 9000 is taken")};
        QVERIFY(e.tunnels->openTunnel("build-box", "", "9000", "", ""));
        QTRY_COMPARE(e.tunnels->problem(), QString("local port 9000 is taken"));
        QCOMPARE(done.size(), 0);
        e.env.daemon.tunnelFailure.reset();
        QVERIFY(e.tunnels->openTunnel("build-box", "", "9000", "", ""));
        QTRY_COMPARE(done.size(), 1);
    }

    void itIsReadOnlyWhileShownAndAfterAChange()
    {
        Env e;
        e.env.daemon.tunnelsChanged();
        QTest::qWait(100);
        QCOMPARE(e.env.server.countOf("tunnels.list"), 0);
        e.show();
        e.env.daemon.tunnelsChanged();
        QTRY_COMPARE(e.env.server.countOf("tunnels.list"), 2);
        e.tunnels->setShown(false);
        e.env.daemon.tunnelsChanged();
        QTest::qWait(100);
        QCOMPARE(e.env.server.countOf("tunnels.list"), 2);
    }

    void openCloseForgetAndAgain()
    {
        Env e;
        e.show();
        QVERIFY(!e.tunnels->openTunnel("build-box", "", "70000", "", ""));
        QCOMPARE(e.env.server.countOf("tunnels.open"), 0);
        QVERIFY(e.tunnels->openTunnel("build-box", "", "9000", "", "admin"));
        QTRY_COMPARE(e.tunnels->rows()->rowCount(), 6);
        const auto p = e.env.server.requests().last().second;
        QVERIFY(!p.contains("local_port") && !p.contains("target_host"));
        e.tunnels->close("new");
        QTRY_COMPARE(e.tunnels->rows()->rowCount(), 5);
        e.tunnels->forget("t0");
        QTRY_COMPARE(e.tunnels->rows()->rowCount(), 4);
        e.env.daemon.tunnelFailure = {-32005, QStringLiteral("local port 8080 is taken")};
        e.tunnels->reopen("t4");
        QTRY_COMPARE(e.tunnels->problem(), QString("local port 8080 is taken"));
        QCOMPARE(e.env.server.countOf("tunnels.close"), 1); // only the one asked for above: "Open again" closes nothing
        QVERIFY(e.tunnels->rows()->rowOf("t4") >= 0);
    }

    void theAgentIsToldWithoutReturnAndTheAddressCopied()
    {
        StubTerminals terminals;
        Env e;
        e.env.controller.question()->setTerminals(&terminals);
        e.show();
        QSignalSpy copied(e.tunnels, &TunnelsController::copyRequested);
        e.tunnels->copy("t1");
        QCOMPARE(copied.at(0).at(0).toString(), QString("127.0.0.1:15432"));
        QSignalSpy link(e.tunnels, &TunnelsController::linkRequested);
        e.tunnels->openWeb("t3"); // not open yet
        QCOMPARE(link.size(), 0);
        const QString agent = e.env.controller.liveAgents().first().toMap().value("id").toString();
        // A half-typed line of the owner: nothing is typed into it.
        terminals.used.inputAt = QDateTime::currentDateTimeUtc();
        e.tunnels->tell("t1", agent);
        QCOMPARE(e.tunnels->said(), QString("There is a line in its terminal. Nothing was sent."));
        QCOMPARE(terminals.all(), QString());
        terminals.used = {};
        e.tunnels->tell("t1", agent);
        QTRY_VERIFY(terminals.all().contains("orders db is reachable at 127.0.0.1:15432."));
        QVERIFY(!terminals.all().contains('\r'));
    }
};

QTEST_MAIN(TstTunnels)
#include "tst_tunnels.moc"
