#include <QSignalSpy>
#include <QTemporaryDir>
#include <QtTest>

#include "client/coreclient.h"
#include "testing/fakeserver.h"

using namespace sy;

class TstClient : public QObject {
    Q_OBJECT
    QTemporaryDir dir;
    QString sock() const { return dir.filePath("core.sock"); }

    static void answerHandshake(FakeServer &s)
    {
        s.setHandler("system.ping", [](const QJsonObject &) { return FakeReply::ok(QJsonObject{{"version", "0.1.0"}}); });
        s.setHandler("events.subscribe", [](const QJsonObject &) { return FakeReply::ok(); });
    }
    static bool waitFor(const std::function<bool()> &pred, int ms = 3000) { return QTest::qWaitFor(pred, ms); }

private slots:
    void socketPathHonoursEnvironment()
    {
        qputenv("SWITCHYARD_SOCKET", "/tmp/custom.sock");
        QCOMPARE(CoreClient::defaultSocketPath(), QString("/tmp/custom.sock"));
        qunsetenv("SWITCHYARD_SOCKET");
        qputenv("XDG_RUNTIME_DIR", "/run/user/1000");
        QCOMPARE(CoreClient::defaultSocketPath(), QString("/run/user/1000/switchyard.sock"));
    }

    void connectsPingsAndSubscribesBeforeReportingConnected()
    {
        FakeServer server(sock());
        answerHandshake(server);
        QVERIFY(server.listen());
        CoreClient client;
        client.setSocketPath(sock());
        QSignalSpy ready(&client, &CoreClient::ready);
        client.start();
        QVERIFY(waitFor([&] { return client.state() == CoreClient::State::Connected; }));
        QCOMPARE(ready.count(), 1);
        QCOMPARE(client.coreVersion(), QString("0.1.0"));
        QCOMPARE(server.requests().at(0).first, QString("system.ping"));
        QCOMPARE(server.requests().at(1).first, QString("events.subscribe"));
    }

    void theCapabilitiesOfCoreAreKeptAndAnOlderCoreHasNone()
    {
        FakeServer server(sock());
        server.setHandler("system.ping", [](const QJsonObject &) { return FakeReply::ok(QJsonObject{{"version", "0.2.0"}, {"capabilities", QJsonArray{"direct_terminal", "from_the_future"}}}); });
        server.setHandler("events.subscribe", [](const QJsonObject &) { return FakeReply::ok(); });
        QVERIFY(server.listen());
        CoreClient client;
        client.setSocketPath(sock());
        client.start();
        QVERIFY(waitFor([&] { return client.state() == CoreClient::State::Connected; }));
        QVERIFY(client.hasCapability("direct_terminal"));
        QVERIFY(!client.hasCapability("other"));
        client.stop();
        answerHandshake(server); // the same Core, now answering like an older one
        client.start();
        QVERIFY(waitFor([&] { return client.state() == CoreClient::State::Connected; }));
        QVERIFY(!client.hasCapability("direct_terminal")); // not remembered from the earlier connection
    }

    void answersAreMatchedToRequestsEvenWhenOutOfOrder()
    {
        FakeServer server(sock());
        answerHandshake(server);
        server.setHandler("sessions.get", [](const QJsonObject &) { return FakeReply::defer(); });
        server.setHandler("sessions.list", [](const QJsonObject &) { return FakeReply::ok(QJsonArray{"fast"}); });
        QVERIFY(server.listen());
        CoreClient client;
        client.setSocketPath(sock());
        client.start();
        QVERIFY(waitFor([&] { return client.state() == CoreClient::State::Connected; }));
        QString slow, fast;
        client.call("sessions.get", {{"id", "x"}}, this, [&](const RpcResult &r) { slow = r.result.toObject().value("v").toString(); });
        client.call("sessions.list", {}, this, [&](const RpcResult &r) { fast = r.result.toArray().at(0).toString(); });
        QVERIFY(waitFor([&] { return fast == "fast"; }));
        QVERIFY(slow.isEmpty());
        QVERIFY(waitFor([&] { return server.countOf("sessions.get") == 1; }));
        server.release("sessions.get", FakeReply::ok(QJsonObject{{"v", "slow"}}));
        QVERIFY(waitFor([&] { return slow == "slow"; }));
    }

    void rpcErrorsKeepTheirCodeAndMessage()
    {
        FakeServer server(sock());
        answerHandshake(server);
        server.setHandler("policies.save", [](const QJsonObject &) { return FakeReply::error(-32002, "admin token required"); });
        QVERIFY(server.listen());
        CoreClient client;
        client.setSocketPath(sock());
        client.start();
        QVERIFY(waitFor([&] { return client.state() == CoreClient::State::Connected; }));
        std::optional<RpcResult> got;
        client.call("policies.save", {}, this, [&](const RpcResult &r) { got = r; });
        QVERIFY(waitFor([&] { return got.has_value(); }));
        QVERIFY(!got->ok);
        QCOMPARE(got->errorCode, error_code::AdminRequired);
        QCOMPARE(got->errorMessage, QString("admin token required"));
    }

    void pushedEventsAreParsedAndEmitted()
    {
        FakeServer server(sock());
        answerHandshake(server);
        QVERIFY(server.listen());
        CoreClient client;
        client.setSocketPath(sock());
        QSignalSpy spy(&client, &CoreClient::eventReceived);
        client.start();
        QVERIFY(waitFor([&] { return client.state() == CoreClient::State::Connected; }));
        server.pushEvent({{"type", "inbox_changed"}, {"data", QJsonObject{{"unseen", 4}}}});
        server.pushEvent({{"type", "garbage"}, {"data", QJsonObject()}}); // ignored
        QVERIFY(waitFor([&] { return spy.count() == 1; }));
        QCOMPARE(spy.at(0).at(0).value<Event>().unseen, 4u);
    }

    void callsWhileDisconnectedFailImmediately()
    {
        CoreClient client;
        client.setSocketPath(sock());
        std::optional<RpcResult> got;
        client.call("sessions.list", {}, this, [&](const RpcResult &r) { got = r; });
        QVERIFY(got.has_value());
        QCOMPARE(got->errorCode, error_code::Disconnected);
    }

    void inFlightCallsFailWhenTheDaemonDropsAndTheClientReconnects()
    {
        FakeServer server(sock());
        answerHandshake(server);
        server.setHandler("sessions.get", [](const QJsonObject &) { return FakeReply::defer(); });
        QVERIFY(server.listen());
        CoreClient client;
        client.setSocketPath(sock());
        client.setReconnectDelays(20, 100);
        QSignalSpy ready(&client, &CoreClient::ready);
        client.start();
        QVERIFY(waitFor([&] { return client.state() == CoreClient::State::Connected; }));
        std::optional<RpcResult> got;
        client.call("sessions.get", {{"id", "x"}}, this, [&](const RpcResult &r) { got = r; });
        QVERIFY(waitFor([&] { return server.countOf("sessions.get") == 1; }));
        server.dropClients();
        QVERIFY(waitFor([&] { return got.has_value(); }));
        QCOMPARE(got->errorCode, error_code::Disconnected);
        QVERIFY(waitFor([&] { return ready.count() == 2; })); // re-handshake so callers can re-list
    }

    void keepsRetryingUntilTheDaemonAppears()
    {
        CoreClient client;
        client.setSocketPath(sock());
        client.setReconnectDelays(20, 60);
        QSignalSpy states(&client, &CoreClient::stateChanged);
        client.start();
        QTest::qWait(150);
        QVERIFY(client.state() != CoreClient::State::Connected);
        QVERIFY(!client.lastError().isEmpty());
        FakeServer server(sock());
        answerHandshake(server);
        QVERIFY(server.listen());
        QVERIFY(waitFor([&] { return client.state() == CoreClient::State::Connected; }));
    }

    void stopClosesTheSocketAndStopsRetrying()
    {
        FakeServer server(sock());
        answerHandshake(server);
        QVERIFY(server.listen());
        CoreClient client;
        client.setSocketPath(sock());
        client.start();
        QVERIFY(waitFor([&] { return client.state() == CoreClient::State::Connected; }));
        client.stop();
        QCOMPARE(client.state(), CoreClient::State::Disconnected);
        QTest::qWait(100);
        QCOMPARE(server.clientCount(), 0);
    }

    void callbackIsNotInvokedAfterItsContextIsDestroyed()
    {
        FakeServer server(sock());
        answerHandshake(server);
        server.setHandler("sessions.get", [](const QJsonObject &) { return FakeReply::defer(); });
        QVERIFY(server.listen());
        CoreClient client;
        client.setSocketPath(sock());
        client.start();
        QVERIFY(waitFor([&] { return client.state() == CoreClient::State::Connected; }));
        bool called = false;
        auto *ctx = new QObject;
        client.call("sessions.get", {}, ctx, [&](const RpcResult &) { called = true; });
        QVERIFY(waitFor([&] { return server.countOf("sessions.get") == 1; }));
        delete ctx;
        server.release("sessions.get", FakeReply::ok());
        QTest::qWait(100);
        QVERIFY(!called);
    }
};

QTEST_GUILESS_MAIN(TstClient)
#include "tst_client.moc"
