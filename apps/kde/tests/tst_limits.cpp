// The limits of the plans, and the line typed after one resets (spec 0.1.13, 40).
#include "coreenv.h"
#include "models/limits.h"
#include "stubterminals.h"

using namespace sy;

class TstLimits : public QObject {
    Q_OBJECT
    static QVariantMap tool(AppController &c, int i) { return c.limits()->tools(c.limits()->now()).value(i).toMap(); }
    static QString line(AppController &c, int i, int w) { return tool(c, i).value("windows").toList().value(w).toMap().value("line").toString(); }

    struct Typing {
        CoreEnv env;
        StubTerminals terminals;
        QDateTime submitted = QDateTime::currentDateTimeUtc().addSecs(-600);
        int seq = 0;
        Typing() : env([](FakeDaemon &d) { d.seedLimits(); })
        {
            QVERIFY(env.connected());
            env.controller.question()->setTerminals(&terminals);
            terminals.used.started = submitted.addSecs(-600);
            stop(true);
        }
        ~Typing() { env.controller.question()->setTerminals(nullptr); }
        /// A wind-down is typed while the switch waits for the turn to end.
        void switching(std::optional<SwitchPhase> phase)
        {
            Session s = env.daemon.sessions["s3"];
            s.switching = phase ? std::optional<Switching>(Switching{AgentKind::Codex, *phase, {}, false}) : std::nullopt;
            env.daemon.pushSession(s);
            QTest::qWait(100);
        }
        void stop(bool on)
        {
            Session s = env.daemon.sessions["s3"];
            s.question.reset();
            s.limitStop = on ? std::optional<LimitStop>(LimitStop{"claude", "five_hours", submitted.addSecs(300), 0}) : std::nullopt;
            env.daemon.pushSession(s);
        }
        QJsonObject event(const QString &id) const
        {
            return {{"type_id", id}, {"session_id", "s3"}, {"client_id", env.controller.clientId()}, {"reason", "limit_reset"},
                    {"submitted_at", submitted.toString(Qt::ISODateWithMs)},
                    {"steps", QJsonArray{QJsonObject{{"paste", "Continue where you stopped."}}, QJsonObject{{"key", "enter"}}}}};
        }
        /// The answer to a fresh request: "" when it was typed.
        QString ask(const std::function<void(QJsonObject &)> &edit = {})
        {
            QJsonObject data = event(QString::number(++seq));
            if (edit) edit(data);
            terminals.typed.clear();
            const int before = env.daemon.typedAnswers.size();
            env.server.pushEvent({{"type", "terminal_type"}, {"data", data}});
            if (!QTest::qWaitFor([&] { return env.daemon.typedAnswers.size() > before; }, 4000)) return "no answer";
            const QJsonObject a = env.daemon.typedAnswers.last();
            return a.value("typed").toBool() ? QString() : a.value("reason").toString();
        }
    };

private slots:
    void theLinesSayOnlyWhatTheToolTold()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedLimits(); });
        QVERIFY(env.connected());
        QTRY_COMPARE(env.controller.limits()->tools(env.controller.limits()->now()).size(), 2);
        QCOMPARE(tool(env.controller, 0).value("windows").toList().value(0).toMap().value("label").toString(), QString("Claude Code, 5 hours"));
        QVERIFY(line(env.controller, 0, 0).startsWith("at this speed full at "));
        QVERIFY(line(env.controller, 0, 1).startsWith("enough until "));
        QVERIFY(tool(env.controller, 0).value("windows").toList().value(1).toMap().value("age").toString().startsWith("as of "));
        QCOMPARE(tool(env.controller, 1).value("notTold").toString(), QString("Codex does not tell how much is left"));
        QCOMPARE(tool(env.controller, 1).value("credits").toString(), QString("Credits left: yes"));
        QCOMPARE(env.controller.limits()->summary(env.controller.limits()->now()), QString("Claude 78% \u00b7 Codex ?"));
        // The computer slept past a reset and past the time it would have been full: no time of the past is promised.
        const double later = env.controller.limits()->now() + 3600 * 1000;
        const auto at = [&](double now, int w) {
            return env.controller.limits()->tools(now).value(0).toMap().value("windows").toList().value(w).toMap();
        };
        QVERIFY(!at(later, 0).value("line").toString().contains("full at"));
        QVERIFY(at(later + 7200 * 1000, 0).value("line").toString().startsWith("new since "));
        QCOMPARE(at(later + 7200 * 1000, 0).value("percent").toInt(), -1);
    }

    // Asked again as time passes: nothing is announced for a time that is over.
    void noLinePromisesATimeOfThePast()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedLimits(); });
        QVERIFY(env.connected());
        LimitsController *limits = env.controller.limits();
        QTRY_COMPARE(limits->tools(limits->now()).size(), 2);
        Session s = env.daemon.sessions["s3"];
        s.limitStop = LimitStop{"claude", "five_hours", QDateTime::currentDateTimeUtc().addSecs(7200), 0};
        env.daemon.pushSession(s);
        QTRY_VERIFY(limits->stopLine("s3", limits->now()).startsWith("Limit reached, new at "));
        QVERIFY(limits->waitingLine(limits->now()).startsWith("1 agent would go on at "));
        const double later = limits->now() + 3 * 3600 * 1000;
        QVERIFY(limits->stopLine("s3", later).startsWith("Limit reached; it reset at "));
        QVERIFY2(limits->waitingLine(later).startsWith("1 agent waits: the limit reset at "), qPrintable(limits->waitingLine(later)));
    }

    void anOlderAnswerDoesNotReplaceANewerEvent()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedLimits(); d.limitsDeferred = true; });
        QVERIFY(env.connected());
        QTRY_COMPARE(env.server.countOf("limits.get"), 1);
        env.server.pushEvent({{"type", "limits_changed"}, {"data", env.daemon.limits}});
        QTRY_COMPARE(env.controller.limits()->tools(0).size(), 2);
        QVERIFY(env.server.release("limits.get", FakeReply::ok(QJsonObject{{"tools", QJsonArray{}}, {"waiting", QJsonArray{}}})));
        QTest::qWait(100);
        QCOMPARE(env.controller.limits()->tools(0).size(), 2);
    }

    void aSwitchSendsItsOwnKeyOnly()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedLimits(); });
        QVERIFY(env.connected());
        LimitsController *limits = env.controller.limits();
        QVERIFY(!limits->switchOn("continue_after_limit"));
        limits->setSwitch("continue_after_limit", true);
        limits->setSwitch("suggest_agent_by_limits", true);
        QVERIFY(limits->switchOn("continue_after_limit") && limits->switchOn("suggest_agent_by_limits"));
        QTRY_COMPARE(env.server.countOf("settings.save"), 2);
        for (const auto &request : env.server.requests())
            if (request.first == "settings.save") QCOMPARE(request.second.value("settings").toObject().size(), 1);
    }

    void theLineIsTypedOnceAndOnlyIntoAnEmptyPromptLine()
    {
        Typing t;
        const QDateTime before = t.submitted.addSecs(-60);
        QCOMPARE(t.ask(), QString());
        QCOMPARE(t.terminals.all(), QString("\x1b[200~Continue where you stopped.\x1b[201~\r"));
        // Once: the same request again types nothing and gets no second answer.
        const int answered = t.env.daemon.typedAnswers.size();
        t.terminals.typed.clear();
        t.env.server.pushEvent({{"type", "terminal_type"}, {"data", t.event("1")}});
        QJsonObject elsewhere = t.event("other");
        elsewhere.insert("client_id", "another app");
        t.env.server.pushEvent({{"type", "terminal_type"}, {"data", elsewhere}});
        QTest::qWait(200);
        QCOMPARE(t.env.daemon.typedAnswers.size(), answered);
        QVERIFY(t.terminals.typed.isEmpty());
        // A Return sent the line before the agent took its last message.
        t.terminals.used.inputAt = before;
        t.terminals.used.lastWasReturn = true;
        QCOMPARE(t.ask(), QString());
        // Half a sentence, older than the queued message: it still stands there.
        t.terminals.used.lastWasReturn = false;
        QCOMPARE(t.ask(), QString("owner_input"));
        t.terminals.used.lastWasReturn = true;
        t.terminals.used.inputAt = t.submitted.addSecs(5);
        QCOMPARE(t.ask(), QString("owner_input"));
        t.terminals.used.inputAt = {};
        QCOMPARE(t.ask([](QJsonObject &d) { d.remove("submitted_at"); }), QString("failed"));
        t.terminals.used.started = t.submitted.addSecs(5); // started again since
        QCOMPARE(t.ask(), QString("failed"));
        t.terminals.used.started = before;
        Session asking = t.env.daemon.sessions["s3"];
        asking.question = Question{};
        asking.question->id = "q1";
        asking.question->kind = "message";
        t.env.daemon.pushSession(asking);
        QCOMPARE(t.ask(), QString("failed"));
        t.stop(false);
        QCOMPARE(t.ask(), QString("no_mark"));
        t.stop(true);
        t.terminals.serial = 0;
        QCOMPARE(t.ask(), QString("no_terminal"));
        QVERIFY(t.terminals.typed.isEmpty());
    }

    // The path of an attached file that arrives before Return would be sent along with the line.
    void aPasteOfTheAppBetweenTheLineAndReturnHoldsReturnBack()
    {
        Typing t;
        bool attached = false;
        t.terminals.onType = [&t, &attached](const QString &bytes) {
            if (attached || !bytes.contains("Continue")) return;
            attached = true;
            QTimer::singleShot(0, [&t] { t.terminals.type("s3", "\x1b[200~/tmp/a.png \x1b[201~"); });
        };
        QCOMPARE(t.ask(), QString("owner_input"));
        QVERIFY(!t.terminals.all().contains('\r'));
    }

    void aKeyBetweenTheLineAndReturnHoldsReturnBack()
    {
        Typing t;
        t.terminals.onType = [&t](const QString &) { ++t.terminals.used.inputs; };
        QCOMPARE(t.ask(), QString("owner_input"));
        QCOMPARE(t.terminals.all(), QString("\x1b[200~Continue where you stopped.\x1b[201~"));
    }

    // A wind-down is no reset: its steps are typed with no limit mark, after the agent finished its turn.
    void aWindDownIsTypedWithoutALimitMark()
    {
        Typing t;
        t.stop(false);
        t.switching(SwitchPhase::Finishing);
        QCOMPARE(t.ask([](QJsonObject &d) { d["reason"] = "wind_down"; }), QString());
        QCOMPARE(t.terminals.all(), QString("\x1b[200~Continue where you stopped.\x1b[201~\r"));
    }

    void aWindDownKeepsTheOwnersTextAlone()
    {
        Typing t;
        t.terminals.used.inputAt = t.submitted.addSecs(-60);
        t.terminals.used.lastWasReturn = false;
        QCOMPARE(t.ask([](QJsonObject &d) { d["reason"] = "wind_down"; }), QString("owner_input"));
        QVERIFY(t.terminals.typed.isEmpty());
    }

    // The working engine that asked for the wind-down is still the one in the terminal when the line is sent.
    void aWindDownStopsWhenTheWorkingEngineChangesBeforeReturn()
    {
        Typing t;
        t.stop(false);
        t.switching(SwitchPhase::Finishing);
        t.terminals.onType = [&t](const QString &bytes) {
            if (!bytes.startsWith("\x1b[200~")) return;
            QTimer::singleShot(0, [&t] {
                Session changed = t.env.daemon.sessions["s3"];
                changed.agent = AgentKind::Codex;
                t.env.daemon.pushSession(changed);
            });
        };
        QCOMPARE(t.ask([](QJsonObject &d) { d["reason"] = "wind_down"; }), QString("failed"));
        QCOMPARE(t.terminals.all(), QString("\x1b[200~Continue where you stopped.\x1b[201~"));
    }

    // While the switch is stopping, reading or starting, the line is not sent: not before the paste, and not before Return
    // when the phase changes between them.
    void aWindDownStopsWhileTheSwitchIsInItsLastPhases()
    {
        for (const SwitchPhase phase : {SwitchPhase::Stopping, SwitchPhase::Reading, SwitchPhase::Starting}) {
            Typing t;
            t.stop(false);
            const auto setPhase = [&t, phase](std::optional<SwitchPhase> to) {
                Session s = t.env.daemon.sessions["s3"];
                if (!to) {
                    s.switching.reset();
                } else {
                    Switching switching;
                    switching.to = AgentKind::Codex;
                    switching.phase = *to;
                    s.switching = switching;
                }
                t.env.daemon.pushSession(s);
                QTest::qWait(100);
            };
            setPhase(phase);
            QCOMPARE(t.ask([](QJsonObject &d) { d["reason"] = "wind_down"; }), QString("failed"));
            QVERIFY(t.terminals.typed.isEmpty());
            setPhase(SwitchPhase::Finishing);
            t.terminals.onType = [&setPhase, phase](const QString &bytes) {
                if (bytes.startsWith("\x1b[200~")) QTimer::singleShot(0, [&setPhase, phase] { setPhase(phase); });
            };
            QCOMPARE(t.ask([](QJsonObject &d) { d["reason"] = "wind_down"; }), QString("failed"));
            QCOMPARE(t.terminals.all(), QString("\x1b[200~Continue where you stopped.\x1b[201~"));
        }
    }

    // An empty line is only looked at: the same checks as a typed line, without a limit mark and without typing.
    void anEmptyCheckIsAnsweredWithoutTyping()
    {
        Typing t;
        t.stop(false);
        const auto check = [](QJsonObject &d) { d["reason"] = "check_empty"; d["steps"] = QJsonArray{}; };
        QCOMPARE(t.ask(check), QString());
        QVERIFY(t.terminals.typed.isEmpty());
    }

    // A dialog that Core knows of only by the reason the agent waits for: nothing may be pasted into it or confirm it.
    void aDialogWithoutAQuestionStopsEveryTyping()
    {
        Typing t;
        const auto inDialog = [&t](bool on) {
            Session s = t.env.daemon.sessions["s3"];
            s.state = SessionState::WaitingOnMe;
            s.waitingReason = on ? WaitingReason::Terminal : WaitingReason::Interrupted;
            t.env.daemon.pushSession(s);
            QTest::qWait(100);
        };
        const auto windDown = [](QJsonObject &d) { d["reason"] = "wind_down"; };
        inDialog(true);
        QCOMPARE(t.ask(), QString("failed")); // limit_reset
        QCOMPARE(t.ask(windDown), QString("failed"));
        QCOMPARE(t.ask([](QJsonObject &d) { d["reason"] = "check_empty"; d["steps"] = QJsonArray{}; }), QString("failed"));
        QVERIFY(t.terminals.typed.isEmpty());
        inDialog(false);
        t.switching(SwitchPhase::Finishing);
        t.terminals.onType = [&inDialog](const QString &bytes) {
            if (bytes.startsWith("\x1b[200~")) QTimer::singleShot(0, [&inDialog] { inDialog(true); });
        };
        QCOMPARE(t.ask(windDown), QString("failed"));
        QCOMPARE(t.terminals.all(), QString("\x1b[200~Continue where you stopped.\x1b[201~"));
    }

    // The switch that asked for the wind-down may be gone, or further on: then nothing of it is typed.
    void aWindDownIsTypedOnlyWhileTheSwitchWaitsForTheTurn()
    {
        Typing t;
        t.stop(false);
        const auto windDown = [](QJsonObject &d) { d["reason"] = "wind_down"; };
        for (const auto &phase : {std::optional<SwitchPhase>(), std::optional<SwitchPhase>(SwitchPhase::Asks)}) {
            t.switching(phase);
            QCOMPARE(t.ask(windDown), QString("failed"));
            QVERIFY(t.terminals.typed.isEmpty());
        }
        t.switching(SwitchPhase::Finishing);
        QCOMPARE(t.ask(windDown), QString());
    }

    void openCodeIsNamedAsItIsWritten()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedLimits(); });
        QCOMPARE(env.controller.limits()->toolName("opencode"), QString("OpenCode"));
    }

    void anEmptyCheckFindsTheSameFaultsAsATypedLine()
    {
        Typing t;
        const auto check = [](QJsonObject &d) { d["reason"] = "check_empty"; d["steps"] = QJsonArray{}; };
        t.terminals.used.inputAt = t.submitted.addSecs(-60);
        t.terminals.used.lastWasReturn = false;
        QCOMPARE(t.ask(check), QString("owner_input"));
        t.terminals.used.inputAt = {};
        t.terminals.used.lastWasReturn = true;
        Session asking = t.env.daemon.sessions["s3"];
        asking.question = Question{};
        asking.question->id = "q1";
        asking.question->kind = "message";
        t.env.daemon.pushSession(asking);
        QCOMPARE(t.ask(check), QString("failed"));
        t.stop(false);
        asking.question.reset();
        t.env.daemon.pushSession(asking);
        t.terminals.used.started = t.submitted.addSecs(5);
        QCOMPARE(t.ask(check), QString("failed"));
        t.terminals.used.started = t.submitted.addSecs(-600);
        QCOMPARE(t.ask([](QJsonObject &d) { d["reason"] = "check_empty"; d["steps"] = QJsonArray{}; d.remove("submitted_at"); }), QString("failed"));
    }
};

QTEST_MAIN(TstLimits)
#include "tst_limits.moc"
