// A controller talking to a fake Core, for the model tests.
#pragma once

#include <QTemporaryDir>
#include <QtTest>

#include "app/appcontroller.h"
#include "testing/fakedaemon.h"
#include "testing/fakeserver.h"

struct CoreEnv {
    QTemporaryDir dir;
    FakeServer server{dir.filePath("core.sock")};
    FakeDaemon daemon{server};
    AppController controller;
    /// `before` sets the fake up before the app connects.
    explicit CoreEnv(const std::function<void(FakeDaemon &)> &before = {})
    {
        daemon.seedDemo();
        if (before) before(daemon);
        QVERIFY(server.listen());
        controller.client()->setReconnectDelays(20, 100);
        controller.connectToCore(server.socketPath());
    }
    bool connected() { return QTest::qWaitFor([&] { return controller.connectionState() == "connected" && controller.agentCount() > 0; }, 4000); }
};
