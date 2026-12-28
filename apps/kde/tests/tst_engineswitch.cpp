// Switching the engine of an agent: its tabs, the switch itself, and the order at a limit (docs/api.md "Switching the engine").
#include <QSignalSpy>

#include "coreenv.h"
#include "models/engineswitch.h"

using namespace sy;

class TstEngineSwitch : public QObject {
    Q_OBJECT
    static void seed(FakeDaemon &daemon) { daemon.seedSwitch(); }

    /// A session of this app, read from the wire: `extra` is merged into the fields every session has.
    static Session sessionWith(const QJsonObject &extra)
    {
        QJsonObject wire{{"id", "s1"}, {"name", "FIX-1"}, {"agent", "claude"}, {"host", "local"}, {"workspace_kind", "scratch"},
                         {"path", "/work/fix"}, {"state", "review"}, {"created_at", "2026-12-28T10:00:00Z"}};
        for (auto it = extra.begin(); it != extra.end(); ++it) wire.insert(it.key(), it.value());
        return *Session::fromJson(wire);
    }

    static QStringList agentsOf(const QList<EngineChoice> &order)
    {
        QStringList out;
        for (const EngineChoice &choice : order) out << choice.agent.word();
        return out;
    }

private slots:
    void anAgentWithOneEngineHasOneTab()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        const QVariantList tabs = env.controller.engineSwitch()->tabs(sessionWith({}));
        QCOMPARE(tabs.size(), 1);
        const QVariantMap tab = tabs.first().toMap();
        QCOMPARE(tab.value("agent").toString(), QString("claude"));
        QVERIFY(tab.value("working").toBool());
        QVERIFY(!tab.value("paused").toBool());
    }

    void theTabsKeepTheOrderOfFirstUse()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        const Session session = sessionWith({{"agent", "codex"}, {"engines", QJsonArray{
            QJsonObject{{"agent", "claude"}, {"paused_at", "2026-12-28T11:00:00Z"}, {"limit_resets_at", "2026-12-28T16:00:00Z"}},
            QJsonObject{{"agent", "codex"}, {"by_itself", false}}}}});
        const QVariantList tabs = env.controller.engineSwitch()->tabs(session);
        QCOMPARE(tabs.size(), 2);
        const QVariantMap paused = tabs.at(0).toMap(), working = tabs.at(1).toMap();
        QCOMPARE(paused.value("agent").toString(), QString("claude"));
        QVERIFY(paused.value("paused").toBool());
        QVERIFY(!paused.value("working").toBool());
        QCOMPARE(paused.value("resetsAt").toDateTime().toUTC(), QDateTime::fromString("2026-12-28T16:00:00Z", Qt::ISODate));
        QCOMPARE(working.value("agent").toString(), QString("codex"));
        QVERIFY(working.value("working").toBool());
        QVERIFY(!working.value("paused").toBool());
    }

    void aSwitchSendsWhatWasChosen()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        env.daemon.setState("s1", SessionState::Review, std::nullopt);
        QTRY_VERIFY(env.controller.session("s1").has_value());
        env.controller.engineSwitch()->switchTo("s1", "codex", "Keep the tests green.", "", false);
        QTRY_COMPARE(env.daemon.switches.size(), 1);
        const QJsonObject sent = env.daemon.switches.first();
        QCOMPARE(sent.value("id").toString(), QString("s1"));
        QCOMPARE(sent.value("agent").toString(), QString("codex"));
        QCOMPARE(sent.value("remark").toString(), QString("Keep the tests green."));
        QVERIFY(!sent.contains("when"));
        QVERIFY(!sent.contains("accept_gaps"));
        QTRY_COMPARE(env.daemon.sessions.value("s1").agent.word(), QString("codex"));
    }

    void aRefusalForWorkIsAskedAbout()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        env.daemon.setState("s1", SessionState::Running, std::nullopt);
        QSignalSpy refused(env.controller.engineSwitch(), &EngineSwitchController::refused);
        env.controller.engineSwitch()->switchTo("s1", "codex", "", "", false);
        QTRY_COMPARE(refused.count(), 1);
        QCOMPARE(refused.first().at(0).toString(), QString("s1"));
        QCOMPARE(refused.first().at(1).toString(), QString("working"));
        QCOMPARE(env.daemon.sessions.value("s1").agent.word(), QString("claude"));
    }

    void anOlderCoreIsAskedNothing()
    {
        CoreEnv env; // no engine_switch capability
        QVERIFY(env.connected());
        QTRY_VERIFY(!env.controller.engineSwitch()->supported());
        env.controller.engineSwitch()->switchTo("s1", "codex", "", "", false);
        env.controller.engineSwitch()->cancel("s1");
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("sessions.switch_engine"), 0);
        QCOMPARE(env.server.countOf("sessions.switch_cancel"), 0);
    }

    void anUnknownEngineInATabIsLeftOut()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        const Session session = sessionWith({{"engines", QJsonArray{
            QJsonObject{{"agent", "gemini"}, {"paused_at", "2026-12-28T11:00:00Z"}},
            QJsonObject{{"agent", "codex"}, {"by_itself", false}}}}});
        const QVariantList tabs = env.controller.engineSwitch()->tabs(session);
        QCOMPARE(tabs.size(), 1);
        QCOMPARE(tabs.first().toMap().value("agent").toString(), QString("codex"));
    }

    void movingKeepsEveryEngine()
    {
        QList<EngineChoice> order = OnLimit{}.order;
        order[0].used = false;
        const QStringList shipped{"claude", "codex", "opencode"};
        QCOMPARE(agentsOf(order), shipped);
        QCOMPARE(agentsOf(EngineSwitchController::move(order, 0, 1)), (QStringList{"codex", "claude", "opencode"}));
        QCOMPARE(agentsOf(EngineSwitchController::move(order, 1, -1)), (QStringList{"codex", "claude", "opencode"}));
        QCOMPARE(agentsOf(EngineSwitchController::move(order, 2, 1)), shipped);
        QCOMPARE(agentsOf(EngineSwitchController::move(order, 0, -1)), shipped);
        QVERIFY(!EngineSwitchController::move(order, 0, 2)[2].used);
    }
};

QTEST_MAIN(TstEngineSwitch)
#include "tst_engineswitch.moc"
