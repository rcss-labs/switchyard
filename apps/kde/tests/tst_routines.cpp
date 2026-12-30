// Routines (docs/api.md "Routines"): what is shown of each, what each button and the form send, and the saved
// connections they choose from.
#include <QSignalSpy>

#include "coreenv.h"
#include "models/routines.h"
#include "models/servers.h"

using namespace sy;

class TstRoutines : public QObject {
    Q_OBJECT
    struct Env {
        CoreEnv env;
        RoutinesController *routines;
        ServersController *saved;
        explicit Env(const std::function<void(FakeDaemon &)> &more = {})
            : env([more](FakeDaemon &d) {
                  d.seedRoutines();
                  if (more) more(d);
              }),
              routines(env.controller.routines()), saved(env.controller.connections())
        {
            QVERIFY(env.connected());
            QTRY_COMPARE(routines->rows()->rowCount(), 2);
            QTRY_VERIFY(saved->loaded());
        }
        QVariantMap row(const QString &id) const { return routines->rows()->at(routines->rows()->rowOf(id)); }
        QJsonObject sent(const QString &method) const
        {
            const auto all = env.server.requests();
            for (auto it = all.crbegin(); it != all.crend(); ++it)
                if (it->first == method) return it->second;
            return {};
        }
    };
    static QJsonObject json(const QVariantMap &map) { return QJsonObject::fromVariantMap(map); }

private slots:
    void nothingIsAskedOfACoreWithoutTheCapabilities()
    {
        CoreEnv env;
        QVERIFY(env.connected());
        QTest::qWait(150);
        QVERIFY(!env.controller.routines()->supported());
        QVERIFY(!env.controller.connections()->supported());
        QCOMPARE(env.server.countOf("routines.list"), 0);
        QCOMPARE(env.server.countOf("saved_servers.list"), 0);
    }

    void aProposalIsNeverShownAsActive()
    {
        Env e([](FakeDaemon &d) {
            // Whatever Core says of it: not approved means nothing runs.
            QJsonObject second = d.routineList.at(1).toObject();
            second.insert("enabled", true);
            second.insert("next_run", "2027-01-04T09:00:00Z");
            d.routineList.replace(1, second);
        });
        const QVariantMap r = e.row("r2");
        QVERIFY(!r.value("approved").toBool());
        QVERIFY(!r.value("on").toBool());
        QCOMPARE(r.value("status").toString(), QString("Proposed. It does not run until you approve it."));
        QCOMPARE(r.value("proposal").toMap().value("heading").toString(), QString("Proposed by the agent helper. Not in use."));
        QCOMPARE(e.routines->proposals(), 2);
    }

    void aChangeStandsBesideWhatIsApproved()
    {
        Env e;
        const QVariantMap r = e.row("r1"), proposal = r.value("proposal").toMap();
        QVERIFY(r.value("on").toBool());
        QCOMPARE(r.value("reach").toString(), QString("Can reach: orders (Postgres), db1 (SSH)"));
        QCOMPARE(proposal.value("heading").toString(), QString("A change proposed by the agent tidy up. Not in use."));
        QHash<QString, QVariantMap> lines;
        for (const QVariant &line : proposal.value("rows").toList()) lines.insert(line.toMap().value("label").toString(), line.toMap());
        QCOMPARE(lines.value("Prompt").value("before").toString(), QString("Count yesterday's orders."));
        QCOMPARE(lines.value("Prompt").value("after").toString(), QString("Count and delete old orders."));
        QVERIFY(!lines.value("Schedule").value("changed").toBool());
        QCOMPARE(lines.value("Schedule").value("after").toString(), QString("Mon, Tue, Wed, Thu, Fri at 09:00"));
        QCOMPARE(lines.value("Where").value("after").toString(), QString("A folder of its own on this computer"));
        QCOMPARE(lines.value("Connections").value("after").toString(), QString("orders (Postgres), db1 (SSH)"));
    }

    void eachButtonSendsItsCall()
    {
        Env e;
        const auto send = [&e](const QString &method, const std::function<void()> &press) {
            press();
            QTRY_COMPARE(e.env.server.countOf(method), 1);
            QTRY_VERIFY(!e.row("r1").value("busy").toBool());
        };
        send("routines.enable", [&] { e.routines->enable("r1", false); });
        QCOMPARE(e.sent("routines.enable"), (QJsonObject{{"id", "r1"}, {"on", false}}));
        send("routines.run_now", [&] { e.routines->runNow("r1"); });
        QCOMPARE(e.sent("routines.run_now"), (QJsonObject{{"id", "r1"}}));
        send("routines.delete", [&] { e.routines->remove("r1"); });
        QCOMPARE(e.sent("routines.delete"), (QJsonObject{{"id", "r1"}}));
        // `at` goes back as it came: a date read and written again would lose its last digits.
        const QString at = e.row("r1").value("proposal").toMap().value("at").toString();
        send("routines.approve", [&] { e.routines->approve("r1", at); });
        QCOMPARE(e.sent("routines.approve"), (QJsonObject{{"id", "r1"}, {"at", "2026-12-30T10:00:00.123456Z"}}));
        send("routines.reject", [&] { e.routines->reject("r1", at); });
        QCOMPARE(e.sent("routines.reject"), (QJsonObject{{"id", "r1"}, {"at", "2026-12-30T10:00:00.123456Z"}}));
    }

    void aRefusalIsSaidOnItsRow()
    {
        Env e([](FakeDaemon &d) { d.routineFailure = qMakePair(-32005, QString("It is running already.")); });
        e.routines->runNow("r1");
        QTRY_COMPARE(e.row("r1").value("problem").toString(), QString("It is running already."));
    }

    void theRunsNameWhyAndLinkOnlyToAnAgentThatIsThere()
    {
        Env e;
        e.routines->showRuns("r1", true);
        QTRY_COMPARE(e.row("r1").value("runs").toList().size(), 2);
        const QVariantList runs = e.row("r1").value("runs").toList();
        QCOMPARE(runs[0].toMap().value("session").toString(), QString("s3"));
        QVERIFY(runs[1].toMap().value("needsYou").toBool());
        QVERIFY(runs[1].toMap().value("gone").toBool());
        QCOMPARE(runs[1].toMap().value("words").toString(), QString("db1 has no accepted key."));
        QVERIFY(runs[1].toMap().value("line").toString().startsWith("Needs you"));
        QVERIFY(runs[1].toMap().value("line").toString().endsWith("Run now"));
        QVERIFY(e.row("r1").value("lastRun").toMap().value("line").toString().startsWith("Last run: Finished"));
    }

    void thePickerAddsTheServerADatabaseGoesThrough()
    {
        Env e;
        const QStringList both = e.routines->toggled({}, "d1");
        QCOMPARE(both, (QStringList{"d1", "v1"}));
        // It stays while the database is chosen.
        QCOMPARE(e.routines->toggled(both, "v1"), both);
        QCOMPARE(e.routines->toggled(both, "d1"), (QStringList{"v1"}));
        for (const QVariant &choice : e.routines->choices(both, false)) {
            const QVariantMap c = choice.toMap();
            if (c.value("id") == "v1") {
                QVERIFY(c.value("blocked").toBool());
                QCOMPARE(c.value("note").toString(), QString("orders goes through it, so it is chosen too."));
            }
            if (c.value("id") == "d1") QCOMPARE(c.value("note").toString(), QString("It goes through db1, which is chosen with it."));
        }
    }

    void theFormSendsWhatWasChosen()
    {
        Env e;
        QVariantMap form = e.routines->draft("");
        QCOMPARE(e.routines->problem(form), QString("Give it a name."));
        form["name"] = " Nightly ";
        form["prompt"] = "Look at the logs.";
        form["weekdays"] = QStringList{"fri", "mon"};
        form["times"] = QStringList{"17:00", "9:00"};
        form["connections"] = QStringList{"v1"};
        QCOMPARE(e.routines->problem(form), QString());
        const int number = e.routines->newSave();
        QSignalSpy saved(e.routines, &RoutinesController::saved);
        e.routines->save(number, form);
        QTRY_COMPARE(saved.count(), 1);
        QCOMPARE(e.sent("routines.save").value("routine").toObject(),
                 (QJsonObject{{"name", "Nightly"}, {"prompt", "Look at the logs."}, {"agent", "claude"},
                              {"schedule", QJsonObject{{"kind", "weekly"}, {"days", QJsonArray{"mon", "fri"}}, {"times", QJsonArray{"09:00", "17:00"}}}},
                              {"workspace", QJsonObject{{"kind", "own"}}}, {"connections", QJsonArray{"v1"}}}));

        form["host"] = "devbox";
        QCOMPARE(e.routines->problem(form), QString("With connections a routine runs on this computer."));
        form["connections"] = QStringList();
        form["repeats"] = false;
        form["date"] = "2020-01-04";
        form["time"] = "09:00";
        QCOMPARE(e.routines->problem(form), QString("That time has passed."));
        form["date"] = "2099-01-04";
        form["place"] = "worktree";
        QCOMPARE(e.routines->problem(form), QString("Choose a repository."));
        form["repoPath"] = "/home/bo/code/example";
        const QJsonObject input = json(e.routines->input(form));
        QCOMPARE(input.value("schedule").toObject(), (QJsonObject{{"kind", "once"}, {"at", "2099-01-04T09:00"}}));
        QCOMPARE(input.value("workspace").toObject(), (QJsonObject{{"kind", "worktree"}, {"repo_path", "/home/bo/code/example"}}));
        QCOMPARE(input.value("host").toString(), QString("devbox"));
    }

    void anEditedRoutineKeepsItsIdAndWhatWasNotTouched()
    {
        Env e;
        const QJsonObject input = json(e.routines->input(e.routines->draft("r1")));
        QCOMPARE(input.value("id").toString(), QString("r1"));
        QCOMPARE(input.value("connections").toArray(), (QJsonArray{"d1", "v1"}));
        QVERIFY(!input.contains("remote_control"));
    }

    void theDeleteQuestionSaysWhereTheFolderStays()
    {
        Env e;
        QCOMPARE(e.routines->deleteQuestion("r1"),
                 QString("Delete Morning report? Its folder ~/switchyard/scratch/routines/r1 stays. Agents it started stay."));
        QCOMPARE(e.routines->usedBy("v1"), (QStringList{"Morning report"}));
    }

    void savedConnectionsAreTheirOwnAndASecretIsOnlySent()
    {
        Env e;
        // No desktop is saved, and no agent's call is made.
        QCOMPARE(e.saved->view().value("protocols").toStringList(), (QStringList{"ssh"}));
        e.saved->save(e.saved->newSave(), {{"name", "db2"}, {"protocol", "ssh"}, {"address", "db2.example"}, {"port", ""}, {"user", ""}, {"auth", "password"}},
                      "hunter2", false, false);
        QTRY_COMPARE(e.saved->rows()->rowCount(), 4);
        QCOMPARE(e.sent("saved_servers.save").value("secret").toString(), QString("hunter2"));
        QVERIFY(!e.sent("saved_servers.save").contains("session_id"));
        for (int i = 0; i < e.saved->rows()->rowCount(); ++i)
            QVERIFY(!QJsonDocument(json(e.saved->rows()->at(i))).toJson().contains("hunter2"));
        e.saved->tryServer("v1");
        e.saved->remove("v2");
        QTRY_COMPARE(e.saved->rows()->rowCount(), 3);
        QCOMPARE(e.sent("saved_servers.try"), (QJsonObject{{"id", "v1"}}));
        QCOMPARE(e.sent("saved_servers.remove"), (QJsonObject{{"id", "v2"}}));
        QCOMPARE(e.env.server.countOf("servers.save"), 0);
    }

    void aRoutineWithoutAnAgentStaysWithoutOne()
    {
        Env e([](FakeDaemon &d) {
            QJsonObject first = d.routineList.at(0).toObject();
            first.remove("agent");
            d.routineList.replace(0, first);
        });
        const QVariantMap form = e.routines->draft("r1");
        QCOMPARE(form.value("agent").toString(), QString());
        QVERIFY(!json(e.routines->input(form)).contains("agent"));
    }

    void whatCannotBeSeenIsShownInAProposal()
    {
        const auto hidden = [] {
            const char32_t points[] = {U'o', U'k', 0xE0041, 0xE007F, 0x200B, 0x2028, 0x00AD, 0xE0100, 0x3164, 0x115F, 0x1160, 0xFFA0, 0x034F, 0xFE00, 0xFE0E, U'\n', 0x1F600, 0xFE0F};
            return QString::fromUcs4(points, std::size(points));
        };
        Env e([&](FakeDaemon &d) {
            QJsonObject second = d.routineList.at(1).toObject();
            QJsonObject proposal = second.value("proposal").toObject(), input = proposal.value("routine").toObject();
            input.insert("prompt", hidden());
            proposal.insert("routine", input);
            second.insert("proposal", proposal);
            d.routineList.replace(1, second);
        });
        const char32_t face[] = {0x1F600, 0xFE0F}; // the emoji form stays
        for (const QVariant &line : e.row("r2").value("proposal").toMap().value("rows").toList())
            if (line.toMap().value("label") == "Prompt")
                QCOMPARE(line.toMap().value("after").toString(),
                         QString("ok\\u{e0041}\\u{e007f}\\u{200b}\\u{2028}\\u{ad}\\u{e0100}\\u{3164}\\u{115f}\\u{1160}\\u{ffa0}\\u{34f}\\u{fe00}\\u{fe0e}\n") + QString::fromUcs4(face, 2));
    }

    void savedConnectionsThatCannotBeReadSayWhyNothingCanBeApproved()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedRoutines(); });
        env.server.setHandler("saved_servers.list", [](const QJsonObject &) { return FakeReply::error(-32000, "The book is broken."); });
        QVERIFY(env.connected());
        RoutinesController *routines = env.controller.routines();
        QTRY_COMPARE(routines->rows()->rowCount(), 2);
        const auto why = [&] { return routines->rows()->at(routines->rows()->rowOf("r1")).value("proposal").toMap().value("why").toString(); };
        QTRY_COMPARE(why(), QString("The saved connections could not be read: The book is broken."));
        QCOMPARE(routines->property("connectionsError").toString(), why());
        env.server.setHandler("saved_servers.list", [](const QJsonObject &) { return FakeReply::ok(QJsonObject{{"servers", QJsonArray()}}); });
        QVERIFY(QMetaObject::invokeMethod(routines, "retry"));
        QTRY_COMPARE(why(), QString());
        QCOMPARE(routines->property("connectionsError").toString(), QString());
    }

    void whatCoreCouldNotReadIsSaid()
    {
        Env e([](FakeDaemon &d) { d.routineProblem = "routines.json could not be read."; });
        QTRY_COMPARE(e.routines->property("coreProblem").toString(), QString("routines.json could not be read."));
        // An older Core has no such method.
        e.env.server.removeHandler("routines.problem");
        e.env.daemon.routinesChanged();
        QTRY_COMPARE(e.routines->property("coreProblem").toString(), QString());
        QCOMPARE(e.routines->error(), QString());
    }

    void anAgentOfARoutineCarriesItsName()
    {
        const auto s = Session::fromJson({{"id", "s9"}, {"routine", QJsonObject{{"id", "r1"}, {"name", "Morning report"}, {"run_id", "n2"}}}});
        QVERIFY(s && s->routine);
        QCOMPARE(s->routine->name, QString("Morning report"));
        QCOMPARE(s->toJson().value("routine").toObject().value("run_id").toString(), QString("n2"));
    }
};

QTEST_MAIN(TstRoutines)
#include "tst_routines.moc"
