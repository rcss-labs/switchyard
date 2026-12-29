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

    void theWorkingEngineHasATabAndOnlyUnknownOthersAreLeftOut()
    {
        CoreEnv env(seed); // no agents.kinds: OpenCode is known all the same
        QVERIFY(env.connected());
        auto *engines = env.controller.engineSwitch();
        const QVariantList tabs = engines->tabs(sessionWith({{"agent", "gemini"}, {"engines", QJsonArray{
            QJsonObject{{"agent", "opencode"}}, QJsonObject{{"agent", "mystery"}}, QJsonObject{{"agent", "gemini"}}}}}));
        QCOMPARE(tabs.size(), 2);
        QCOMPARE(tabs.at(0).toMap().value("name").toString(), QString("OpenCode"));
        QVERIFY(tabs.at(0).toMap().value("paused").toBool()); // not working, without paused_at
        QCOMPARE(tabs.at(1).toMap().value("agent").toString(), QString("gemini"));
        QVERIFY(tabs.at(1).toMap().value("working").toBool());

        env.daemon.switchOptions.append(QJsonObject{{"agent", "gemini"}, {"available", true}});
        QSignalSpy loaded(engines, &EngineSwitchController::optionsLoaded);
        engines->options("s1");
        QTRY_COMPARE(loaded.count(), 1);
        QStringList agents;
        for (const auto &option : loaded.first().at(1).toList()) agents << option.toMap().value("agent").toString();
        QCOMPARE(agents, (QStringList{"claude", "codex", "opencode"}));
    }

    void theWorkingTabResetsWhenItsLimitStopSays()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        const Session session = sessionWith({{"limit_stop", QJsonObject{{"agent", "claude"}, {"window", "five_hours"},
                                                                       {"resets_at", "2026-12-28T16:00:00Z"}}}});
        const QVariantMap tab = env.controller.engineSwitch()->tabs(session).first().toMap();
        QCOMPARE(tab.value("resetsAt").toDateTime().toUTC(), QDateTime::fromString("2026-12-28T16:00:00Z", Qt::ISODate));
    }

    void whenAndAcceptedGapsAreSentAsChosen()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        env.daemon.setState("s1", SessionState::Running, std::nullopt);
        env.daemon.switchGaps = {"Claude Code c1: the file is gone"};
        auto *engines = env.controller.engineSwitch();
        QSignalSpy refused(engines, &EngineSwitchController::refused);
        engines->switchTo("s1", "codex", "", "now", false);
        QTRY_COMPARE(refused.count(), 1);
        QCOMPARE(refused.first().at(1).toString(), QString("gaps"));
        QCOMPARE(refused.first().at(2).toStringList(), QStringList{"Claude Code c1: the file is gone"});
        QCOMPARE(refused.first().value(3).toString(), QString("the switch is refused: gaps"));
        engines->switchTo("s1", "codex", "", "now", true);
        QTRY_COMPARE(env.daemon.switches.size(), 2);
        QCOMPARE(env.daemon.switches.last(), (QJsonObject{{"id", "s1"}, {"agent", "codex"}, {"when", "now"}, {"accept_gaps", true}}));
    }

    void aConflictWithoutAReasonIsAFailureOfThatAgent()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        env.server.setHandler("sessions.switch_engine", [](const QJsonObject &) { return FakeReply::error(error_code::Conflict, "another thing"); });
        auto *engines = env.controller.engineSwitch();
        QSignalSpy refused(engines, &EngineSwitchController::refused);
        QSignalSpy failed(engines, &EngineSwitchController::failed);
        engines->switchTo("s1", "codex", "", "", false);
        QTRY_COMPARE(failed.count(), 1);
        QCOMPARE(refused.count(), 0);
        QCOMPARE(failed.first().at(0).toString(), QString("s1"));
        QCOMPARE(failed.first().value(1).toString(), QString("sessions.switch_engine"));
        QCOMPARE(failed.first().value(2).toString(), QString("another thing"));
    }

    void aPageOfAConversationIsAskedWithoutAPlaceWhenNoneIsSet()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        auto *engines = env.controller.engineSwitch();
        env.daemon.conversationPages.insert("codex", QJsonObject{{"messages", QJsonArray{
            QJsonObject{{"n", 0}}, QJsonObject{{"n", 1}}, QJsonObject{{"n", 2}}}}});
        QSignalSpy loaded(engines, &EngineSwitchController::conversationLoaded);
        QVERIFY(QMetaObject::invokeMethod(engines, "conversation", Q_ARG(QString, "s1"), Q_ARG(QString, "codex")));
        QTRY_COMPARE(loaded.count(), 1);
        QCOMPARE(env.daemon.conversationAsks.last(), (QJsonObject{{"id", "s1"}, {"agent", "codex"}}));
        QCOMPARE(loaded.first().at(2).toMap().value("key").toString(), QString("codex:c1"));
        QVERIFY(QMetaObject::invokeMethod(engines, "conversation", Q_ARG(QString, "s1"), Q_ARG(QString, "codex"), Q_ARG(int, 2)));
        QTRY_COMPARE(loaded.count(), 2);
        QCOMPARE(env.daemon.conversationAsks.last(), (QJsonObject{{"id", "s1"}, {"agent", "codex"}, {"from", 2}}));
        QCOMPARE(loaded.last().at(2).toMap().value("messages").toList().size(), 1);
    }

    void theScreensReachItAndSetTheOrderAtALimit()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        QObject *engines = env.controller.property("engineSwitch").value<QObject *>();
        QVERIFY(engines);
        const QVariantMap limit{{"on", true}, {"order", QVariantList{
            QVariantMap{{"agent", "codex"}, {"use", true}}, QVariantMap{{"agent", "claude"}, {"use", false}}}}};
        QVERIFY(QMetaObject::invokeMethod(engines, "setOnLimit", Q_ARG(QString, "s1"), Q_ARG(QVariantMap, limit)));
        QTRY_COMPARE(env.daemon.onLimitAsks.size(), 1);
        QCOMPARE(env.daemon.onLimitAsks.last(), (QJsonObject{{"id", "s1"}, {"on_limit", QJsonObject::fromVariantMap(limit)}}));
        QVERIFY(QMetaObject::invokeMethod(engines, "setOnLimit", Q_ARG(QString, "s1")));
        QTRY_COMPARE(env.daemon.onLimitAsks.size(), 2);
        QCOMPARE(env.daemon.onLimitAsks.last(), (QJsonObject{{"id", "s1"}}));
    }

    void aSettingsSaveSendsTheOrderOnlyWhenCoreHasOne()
    {
        const auto save = [](CoreEnv &env, const QVariantMap &patch) {
            env.controller.saveSettings(patch, {});
            QJsonObject sent;
            if (!QTest::qWaitFor([&] {
                    for (const auto &request : env.server.requests())
                        if (request.first == "settings.save") sent = request.second.value("settings").toObject();
                    return !sent.isEmpty();
                }, 4000))
                qWarning("nothing was saved");
            return sent;
        };
        CoreEnv older;
        QVERIFY(older.connected());
        const QJsonObject without = save(older, {{"check_for_updates", false}});
        QVERIFY(without.contains("check_for_updates"));
        QVERIFY(!without.contains("on_limit"));

        CoreEnv env(seed);
        QVERIFY(env.connected());
        const QVariantMap limit{{"on", true}, {"order", QVariantList{QVariantMap{{"agent", "codex"}, {"use", false}}}}};
        QCOMPARE(save(env, {{"on_limit", limit}}).value("on_limit").toObject(), QJsonObject::fromVariantMap(limit));
    }

    void onlyWorkAndOpenDialogsNeedWhen()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        auto *engines = env.controller.engineSwitch();
        QSignalSpy refused(engines, &EngineSwitchController::refused);
        env.daemon.setState("s1", SessionState::WaitingOnMe, WaitingReason::Terminal);
        engines->switchTo("s1", "codex", "", "", false);
        QTRY_COMPARE(refused.count(), 1);
        env.daemon.setState("s1", SessionState::WaitingOnMe, WaitingReason::Question);
        engines->switchTo("s1", "codex", "", "", false);
        QTRY_COMPARE(env.daemon.sessions.value("s1").agent.word(), QString("codex"));
        env.daemon.setState("s3", SessionState::WaitingOnMe, WaitingReason::Interrupted);
        engines->switchTo("s3", "codex", "", "", false);
        QTRY_COMPARE(env.daemon.sessions.value("s3").agent.word(), QString("codex"));
        QCOMPARE(refused.count(), 1);
    }

    void aSwitchAfterTheTurnWaitsAndASecondOneIsBusy()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        env.daemon.setState("s1", SessionState::Running, std::nullopt);
        auto *engines = env.controller.engineSwitch();
        QSignalSpy refused(engines, &EngineSwitchController::refused);
        engines->switchTo("s1", "codex", "", "finished", false);
        QTRY_VERIFY(env.daemon.sessions.value("s1").switching.has_value());
        QVERIFY(env.daemon.sessions.value("s1").switching->phase == SwitchPhase::Finishing);
        QCOMPARE(env.daemon.sessions.value("s1").agent.word(), QString("claude"));
        engines->switchTo("s1", "opencode", "", "now", false);
        QTRY_COMPARE(refused.count(), 1);
        QCOMPARE(refused.first().at(1).toString(), QString("busy"));
        env.daemon.finishSwitch("s1");
        QCOMPARE(env.daemon.sessions.value("s1").agent.word(), QString("codex"));
        QVERIFY(!env.daemon.sessions.value("s1").switching.has_value());
    }

    void anEarlierPageAsksOnlyUpToWhatIsThereAndKeepsWhatAShorterAnswerGives()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        env.daemon.conversationLimit = 10; // a page too large for the link keeps its end
        QJsonArray messages;
        for (int n = 0; n < 100; ++n) messages << QJsonObject{{"n", n}};
        env.daemon.conversationPages.insert("claude", QJsonObject{{"messages", messages}});
        auto *engines = env.controller.engineSwitch();
        auto *model = qobject_cast<QAbstractItemModel *>(engines->property("messages").value<QObject *>());
        QVERIFY(model);
        const auto first = [model] { return model->index(0, 0).data(MessagesModel::NumberRole).toInt(); };
        QVERIFY(QMetaObject::invokeMethod(engines, "read", Q_ARG(QString, "s1"), Q_ARG(QString, "claude")));
        QTRY_COMPARE(model->rowCount(), 10);
        QCOMPARE(first(), 90);
        QVERIFY(QMetaObject::invokeMethod(engines, "readEarlier"));
        QTRY_COMPARE(model->rowCount(), 20);
        QCOMPARE(env.daemon.conversationAsks.last(), (QJsonObject{{"id", "s1"}, {"agent", "claude"}, {"from", 30}, {"count", 60}}));
        QCOMPARE(first(), 80);
        QVERIFY(engines->property("earlier").toBool());
        for (int rows = 30; rows <= 100; rows += 10) {
            QVERIFY(QMetaObject::invokeMethod(engines, "readEarlier"));
            QTRY_COMPARE(model->rowCount(), rows);
        }
        QCOMPARE(env.daemon.conversationAsks.last(), (QJsonObject{{"id", "s1"}, {"agent", "claude"}, {"from", 0}, {"count", 10}}));
        QCOMPARE(first(), 0);
        QVERIFY(!engines->property("earlier").toBool());
    }

    void anOlderCoreIsAskedNothing()
    {
        CoreEnv env; // no engine_switch capability
        QVERIFY(env.connected());
        QTRY_VERIFY(!env.controller.engineSwitch()->supported());
        env.controller.engineSwitch()->switchTo("s1", "codex", "", "", false);
        env.controller.engineSwitch()->cancel("s1");
        env.controller.engineSwitch()->options("s1");
        QMetaObject::invokeMethod(env.controller.engineSwitch(), "conversation", Q_ARG(QString, "s1"), Q_ARG(QString, "codex"), Q_ARG(int, 0));
        QMetaObject::invokeMethod(env.controller.engineSwitch(), "setOnLimit", Q_ARG(QString, "s1"), Q_ARG(QVariantMap, QVariantMap()));
        QTest::qWait(100);
        QCOMPARE(env.server.countOf("sessions.switch_engine"), 0);
        QCOMPARE(env.server.countOf("sessions.switch_cancel"), 0);
        QCOMPARE(env.server.countOf("sessions.switch_options"), 0);
        QCOMPARE(env.server.countOf("sessions.conversation"), 0);
        QCOMPARE(env.server.countOf("sessions.on_limit"), 0);
    }

    // The newest choice is kept for each agent, whatever the views show meanwhile: one call at a time, none lost.
    void aChoiceAtALimitWaitsForTheAnswerBeforeIt()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        auto *switching = env.controller.engineSwitch();
        env.server.setHandler("sessions.on_limit", [](const QJsonObject &) { return FakeReply::defer(); });
        const auto choice = [](bool on) { return QVariantMap{{"on", on}, {"order", QVariantList{}}}; };
        switching->setOnLimit("s1", choice(true));
        switching->setOnLimit("s1", choice(false));
        QTRY_COMPARE(env.server.countOf("sessions.on_limit"), 1);
        QCOMPARE(switching->pendingLimit("s1").value("value").toMap().value("on"), QVariant(false));
        QVERIFY(switching->pendingLimit("s2").isEmpty());
        Session answered = env.daemon.sessions.value("s1");
        answered.onLimit = OnLimit{};
        QVERIFY(env.server.release("sessions.on_limit", FakeReply::ok(answered.toJson())));
        QTRY_COMPARE(env.server.countOf("sessions.on_limit"), 2);
        QCOMPARE(env.server.requests().last().second.value("on_limit").toObject().value("on"), QJsonValue(false));
        answered.onLimit->on = true;
        QVERIFY(env.server.release("sessions.on_limit", FakeReply::ok(answered.toJson())));
        QTRY_VERIFY(switching->pendingLimit("s1").isEmpty());
        // The answered agent is taken as it is, without a report of its own.
        QVERIFY(env.controller.session("s1")->onLimit && env.controller.session("s1")->onLimit->on);
    }

    void aFailedCallKeepsTheNewerChoice()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        auto *switching = env.controller.engineSwitch();
        env.server.setHandler("sessions.on_limit", [](const QJsonObject &) { return FakeReply::defer(); });
        switching->setOnLimit("s1", QVariantMap{{"on", true}, {"order", QVariantList{}}});
        switching->setOnLimit("s1", QVariantMap{{"on", false}, {"order", QVariantList{}}});
        QTRY_COMPARE(env.server.countOf("sessions.on_limit"), 1);
        QVERIFY(env.server.release("sessions.on_limit", FakeReply::error(error_code::Internal, "cannot store")));
        QTRY_COMPARE(env.server.countOf("sessions.on_limit"), 2);
        QCOMPARE(env.server.requests().last().second.value("on_limit").toObject().value("on"), QJsonValue(false));
        QVERIFY(!switching->pendingLimit("s1").isEmpty());
        QCOMPARE(switching->limitProblem("s1"), QString()); // of a choice that no longer counts
    }

    void aRefusedChoiceIsSaidUntilTheNextOne()
    {
        CoreEnv env(seed);
        QVERIFY(env.connected());
        auto *switching = env.controller.engineSwitch();
        env.server.setHandler("sessions.on_limit", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "cannot store"); });
        switching->setOnLimit("s1");
        QTRY_COMPARE(switching->limitProblem("s1"), QString("cannot store"));
        QVERIFY(switching->pendingLimit("s1").isEmpty());
        switching->setOnLimit("s1");
        QCOMPARE(switching->limitProblem("s1"), QString());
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
