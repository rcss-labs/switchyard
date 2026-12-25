// The plan screen (spec 0.1.15): every step and where it stands.
#include <QJsonDocument>
#include <QSignalSpy>

#include "coreenv.h"
#include "models/plan.h"
#include "models/tell.h"
#include "planfixture.h"
#include "stubterminals.h"

using namespace sy;

class TstPlan : public QObject {
    Q_OBJECT
    struct Env {
        CoreEnv env;
        PlanController *plan;
        explicit Env(const QString &fixture = "plan", bool show = true)
            : env([&fixture](FakeDaemon &d) { d.seedPlan(fixture); }), plan(env.controller.plan())
        {
            QVERIFY(env.connected());
            // These are about the whole plan: leaving it marks it seen only from there.
            plan->setChoice("all");
            plan->setClock([] { return QDateTime::fromString("2026-12-24T09:54:00Z", Qt::ISODate); });
            if (!show) return;
            env.controller.selectAgent("");
            env.controller.setSection("plan");
            QTRY_VERIFY(plan->looked());
        }
        QVariantMap row(const QString &key) const { return plan->rows()->at(plan->rows()->rowOf(key)); }
        /// The readings that make Core look: what the screen asks, not the mark.
        int looks() const
        {
            int n = 0;
            for (const auto &r : env.server.requests()) n += r.first == "plan.get" && r.second.value("look") != QJsonValue(false);
            return n;
        }
        int glances() const { return env.server.countOf("plan.get") - looks(); }
        QString text(const QString &step) const { return row("s:s:s-release:upload/" + step).value("text").toString(); }
        QStringList keys() const
        {
            QStringList out;
            for (int i = 0; i < plan->rows()->rowCount(); ++i)
                out << plan->rows()->data(plan->rows()->index(i), PlanRows::KeyRole).toString();
            return out;
        }
    };

    struct Busy {
        CoreEnv env;
        PlanController *plan;
        explicit Busy(const QString &picked = {}, std::function<void(FakeDaemon &)> more = {})
            : env([&more](FakeDaemon &d) {
                  seedBusyPlan(d);
                  if (more) more(d);
              }),
              plan(env.controller.plan())
        {
            QVERIFY(env.connected());
            plan->setChoice(picked);
            env.controller.selectAgent("");
            env.controller.setSection("plan");
            QTRY_VERIFY(plan->looked());
        }
        /// The left column as text: "Needs you" headings and "name 7/11 !1" lines.
        QStringList left() const
        {
            QStringList out;
            for (int i = 0; i < plan->agentRows()->rowCount(); ++i) {
                const QVariantMap r = plan->agentRows()->at(i);
                QString line = r.value("kind") == "agent" ? r.value("id").toString() : r.value("name").toString();
                if (!r.value("count").toString().isEmpty()) line += ' ' + r.value("count").toString();
                if (r.value("badge").toInt()) line += " !" + r.value("badge").toString();
                out << line;
            }
            return out;
        }
        /// The page as text: section titles in capitals, goal names in brackets, then the steps' titles.
        QStringList page() const
        {
            QStringList out;
            for (int i = 0; i < plan->agentPage()->rowCount(); ++i) {
                const QVariantMap r = plan->agentPage()->at(i);
                const QString kind = r.value("kind").toString(), title = r.value("title").toString();
                out << (kind == "section" ? title.toUpper() + (r.value("count").toInt() ? ' ' + r.value("count").toString() : QString())
                        : kind == "goalname" ? '[' + title + ']' : kind == "wait" ? "? " + title : title);
            }
            return out;
        }
        void changePlan(const std::function<void(QJsonObject &)> &change)
        {
            change(env.daemon.plan);
            env.daemon.planChanged();
        }
    };

private slots:
    void theAgentsAreListedByWhatTheyNeedWithTheirOwnCounts()
    {
        Busy b;
        QCOMPARE(b.left(), (QStringList{"All agents 15/31", "Needs you", "helper 1/3 !2", "jenkins 1/3", "Working", "yum 7/11",
                                        "timeline 2/5", "eks 0/2", "state 0/1", "Finished", "docdb 2/2", "ami 2/2", "No agent"}));
    }

    void anAgentsPageHoldsItsOwnStepsInOrder()
    {
        Busy b("yum");
        QCOMPARE(b.plan->chosen(), QString("yum"));
        QCOMPARE(b.page(), (QStringList{"NOW", "[The screens of the three apps]",
                                        "Final review of everything, on all three desktops and against a real Yumdrake",
                                        "NEXT", "[Release 0.1.20]", "What is new in 0.1.20", "Merge", "Release 0.1.20", "DONE 7"}));
        b.plan->unfoldAgent("done");
        QCOMPARE(b.page().size(), 9 + 7 + 2); // under their two goals
        QCOMPARE(b.plan->agentHead().value("name").toString(), QString("Yumdrake in Switchyard"));
        QCOMPARE(b.plan->agentHead().value("line").toString(), QString("Claude · switchyard · working for 2 h 1 min"));
        QVERIFY(b.plan->agentHead().value("askable").toBool() && !b.plan->agentHead().contains("goal"));
    }

    void aSharedGoalGivesEachAgentItsSteps()
    {
        Busy b("eks");
        QCOMPARE(b.page(), (QStringList{"NOW", "Autoscaling policy", "NEXT", "Plan in TerraDuckTel"}));
        QCOMPARE(b.plan->agentHead().value("goal").toMap().value("title").toString(), QString("Dev cluster scales by itself"));
        b.plan->choose("state");
        QCOMPARE(b.page(), (QStringList{"NOW", "Move the state of the node group"}));
        b.plan->choose("none");
        QCOMPARE(b.page(), (QStringList{"NEXT", "[Clean up old scratch agents]", "List them"}));
    }

    void whatWaitsForYouStandsFirstAndOnce()
    {
        Busy b;
        QCOMPARE(b.plan->chosen(), QString("helper")); // the first that needs the owner
        // The question's title is the agent's name, which the header already says.
        QCOMPARE(b.page(), (QStringList{"WAITS FOR YOU 2", "? Asks you", "? Choose what to say about the redesign",
                                        "NEXT", "Publish with the release", "DONE 1"}));
        const QVariantMap step = b.plan->agentPage()->at(2);
        QCOMPARE(step.value("action").toString(), QString("Open"));
        // Core sends the note as the wait's text: it is said once.
        QCOMPARE(step.value("text").toString(), QString("Two wordings are ready."));
        QCOMPARE(step.value("note").toString(), QString());
        b.changePlan([](QJsonObject &plan) {
            QJsonArray waits = plan.value("waits").toArray();
            QJsonObject wait = waits.at(1).toObject();
            wait["text"] = "you";
            waits[1] = wait;
            plan["waits"] = waits;
        });
        QTRY_COMPARE(b.plan->agentPage()->at(2).value("note").toString(), QString("Two wordings are ready."));
        b.plan->choose("jenkins");
        QCOMPARE(b.page(), (QStringList{"FAILED 1", "Pin the plugin versions", "NEXT", "Roll out the image", "DONE 1"}));
        QCOMPARE(b.plan->agentHead().value("failure").toString(), QString("The agent's terminal ended with status 1."));
    }

    void manyStepsToComeAreFolded()
    {
        Busy b("yum");
        b.changePlan([](QJsonObject &plan) {
            QJsonArray steps;
            for (int i = 1; i <= 6; ++i) steps << QJsonObject{{"id", QString::number(i)}, {"title", "Step " + QString::number(i)}, {"state", "todo"}, {"session_id", "yum"}};
            plan["groups"] = QJsonArray{QJsonObject{{"id", "g"}, {"goals", QJsonArray{QJsonObject{{"id", "o"}, {"title", "Big"}, {"session_ids", QJsonArray{"yum"}}, {"steps", steps}}}}}};
            plan["waits"] = QJsonArray{};
        });
        QTRY_COMPARE(b.page(), (QStringList{"NEXT", "Step 1", "Step 2", "Step 3", "3 more to come"}));
        b.plan->unfoldAgent("next");
        QCOMPARE(b.page().size(), 8);
        QCOMPARE(b.page().last(), QString("Show less"));
    }

    void thePickIsKeptAndOneThatIsGoneFallsBack()
    {
        Busy b("timeline");
        QSignalSpy picked(b.plan, &PlanController::chose);
        QCOMPARE(b.plan->chosen(), QString("timeline"));
        b.plan->choose("yum");
        QCOMPARE(picked.value(0).value(0).toString(), QString("yum"));
        b.plan->chooseNext(1);
        QCOMPARE(b.plan->chosen(), QString("timeline"));
        b.plan->chooseNext(-2);
        QCOMPARE(b.plan->chosen(), QString("jenkins")); // headings are not stops
        // Coming back opens on it again.
        b.env.controller.setSection("inbox");
        b.env.controller.setSection("plan");
        QCOMPARE(b.plan->chosen(), QString("jenkins"));
        b.changePlan([](QJsonObject &plan) {
            QString json = QString::fromUtf8(QJsonDocument(plan).toJson(QJsonDocument::Compact));
            json.replace("\"jenkins\"", "\"yum\"");
            plan = QJsonDocument::fromJson(json.toUtf8()).object();
        });
        QTRY_COMPARE(b.plan->chosen(), QString("helper"));
        QCOMPARE(picked.count(), 3); // a fallback is not a pick
    }

    void leavingAfterOneAgentAtATimeSeesNothing()
    {
        Busy b("yum");
        b.plan->choose("timeline");
        b.env.controller.setSection("inbox");
        QTest::qWait(200);
        QCOMPARE(b.env.server.countOf("plan.seen"), 0);
    }

    void leavingAfterAllAgentsSeesWhatWasThere()
    {
        Busy b("yum");
        b.plan->choose("all");
        b.plan->choose("yum"); // it was shown; going on to one agent does not undo that
        b.env.controller.setSection("inbox");
        QTRY_COMPARE(b.env.server.countOf("plan.seen"), 1);
        // The next visit starts anew.
        b.env.controller.setSection("plan");
        QTRY_VERIFY(b.plan->looked());
        b.env.controller.setSection("inbox");
        QTest::qWait(200);
        QCOMPARE(b.env.server.countOf("plan.seen"), 1);
    }

    // The plan from before the visit would be "All agents"; what the visit reads is one agent.
    void whatWasNeverOnScreenIsNotTakenForAllAgents()
    {
        CoreEnv env([](FakeDaemon &d) {
            seedBusyPlan(d);
            d.plan["waits"] = QJsonArray{};
            for (Session &s : d.sessions) {
                s.state = SessionState::Done;
                s.question.reset();
            }
        });
        PlanController *plan = env.controller.plan();
        QVERIFY(env.connected());
        QTRY_VERIFY(plan->loaded()); // the quiet reading for the mark
        env.daemon.plan["waits"] = QJsonArray{QJsonObject{{"kind", "pull"}, {"session_id", "yum"}, {"title", "Ready"}, {"url", "https://example.org/1"}}};
        env.controller.selectAgent("");
        env.controller.setSection("plan");
        QTRY_COMPARE(plan->chosen(), QString("yum"));
        env.controller.setSection("inbox");
        QTest::qWait(200);
        QCOMPARE(env.server.countOf("plan.seen"), 0);
    }

    void newChangesUnderOneAgentAreNotSeenByAnEarlierLookAtAll()
    {
        Busy b("yum");
        b.plan->choose("all");
        b.plan->choose("yum");
        b.changePlan([](QJsonObject &plan) {
            QJsonArray changes = plan.value("changes").toArray();
            changes.prepend(QJsonObject{{"at", "2026-12-24T09:50:00Z"}, {"group", "release"}, {"goal", "timeline"}, {"step", "dark"}, {"title", "Colours"}, {"to", "failed"}});
            plan["changes"] = changes;
        });
        QTRY_COMPARE(b.plan->changes().size(), 3);
        b.env.controller.setSection("inbox");
        QTest::qWait(200);
        QCOMPARE(b.env.server.countOf("plan.seen"), 0);
    }

    void aNewConnectionForgetsThatAllAgentsWasShown()
    {
        Busy b("yum");
        b.plan->choose("all");
        b.plan->choose("yum");
        b.plan->setSupported(true); // as on every connection
        b.env.controller.setSection("inbox");
        QTest::qWait(200);
        QCOMPARE(b.env.server.countOf("plan.seen"), 0);
    }

    void showingTheChangesIsNoPick()
    {
        Busy b("yum");
        QSignalSpy picked(b.plan, &PlanController::chose);
        b.plan->showAll();
        QCOMPARE(b.plan->chosen(), QString("all"));
        QCOMPARE(picked.count(), 0);
        b.env.controller.setSection("inbox");
        b.env.controller.setSection("plan");
        QCOMPARE(b.plan->chosen(), QString("yum"));
    }

    void allAgentsByFallbackStaysOnceTheOwnerIsAtIt()
    {
        const auto quiet = [](FakeDaemon &d) {
            d.plan["waits"] = QJsonArray{};
            for (Session &s : d.sessions) {
                s.state = SessionState::Done;
                s.question.reset();
            }
        };
        const auto wake = [](QJsonObject &plan) {
            plan["waits"] = QJsonArray{QJsonObject{{"kind", "pull"}, {"session_id", "yum"}, {"title", "Ready"}, {"url", "https://example.org/1"}}};
        };
        Busy untouched({}, quiet);
        QCOMPARE(untouched.plan->chosen(), QString("all"));
        untouched.changePlan(wake);
        QTRY_COMPARE(untouched.plan->chosen(), QString("yum"));
        Busy b({}, quiet);
        b.plan->keep();
        b.changePlan(wake);
        QTRY_COMPARE(b.left().value(1), QString("Needs you"));
        QCOMPARE(b.plan->chosen(), QString("all"));
    }

    void anAgentThatIsGoneOffersNothingToOpen()
    {
        Busy b("helper", [](FakeDaemon &d) { d.sessions.remove("helper"); });
        QCOMPARE(b.plan->chosen(), QString("helper"));
        QVERIFY(b.left().contains("helper 1/3 !2"));
        QCOMPARE(b.plan->agentHead().value("name").toString(), QString("Release notes"));
        QCOMPARE(b.plan->agentHead().value("line").toString(), QString("This agent is gone"));
        QVERIFY(!b.plan->agentHead().value("open").toBool() && !b.plan->agentHead().value("askable").toBool());
        for (int i = 1; i <= 2; ++i) {
            const QVariantMap wait = b.plan->agentPage()->at(i);
            QCOMPARE(wait.value("action").toString(), QString());
            QCOMPARE(wait.value("why").toString(), QString("its agent is gone"));
        }
    }

    void aWaitThatWasAnsweredHasNoAction()
    {
        Busy b("helper", [](FakeDaemon &d) { d.sessions["helper"].question.reset(); });
        const QVariantMap wait = b.plan->agentPage()->at(1);
        QCOMPARE(wait.value("action").toString(), QString());
        QCOMPARE(wait.value("why").toString(), QString("already answered"));
    }

    void skippedStepsAreDoneButNotCounted()
    {
        Busy b("docdb", [](FakeDaemon &d) {
            QString json = QString::fromUtf8(QJsonDocument(d.plan).toJson(QJsonDocument::Compact));
            d.plan = QJsonDocument::fromJson(json.toUtf8()).object();
            QJsonArray groups = d.plan["groups"].toArray();
            QJsonObject group = groups[1].toObject();
            QJsonArray goals = group["goals"].toArray();
            QJsonObject goal = goals[0].toObject();
            QJsonArray steps = goal["steps"].toArray();
            QJsonObject step = steps[1].toObject();
            step["state"] = "skipped";
            steps[1] = step;
            goal["steps"] = steps;
            goals[0] = goal;
            group["goals"] = goals;
            groups[1] = group;
            d.plan["groups"] = groups;
        });
        QVERIFY(b.left().indexOf("docdb 1/2") > b.left().indexOf("Finished"));
        QCOMPARE(b.page(), QStringList{"DONE 1"});
        QCOMPARE(b.plan->agentPage()->at(0).value("skipped").toInt(), 1);
        b.plan->unfoldAgent("done");
        QCOMPARE(b.page().size(), 3);
    }

    void hiddenGoalsCountNowhereUntilShown()
    {
        Busy b("yum", [](FakeDaemon &d) {
            QJsonArray groups = d.plan["groups"].toArray();
            QJsonObject group = groups[0].toObject();
            QJsonArray goals = group["goals"].toArray();
            QJsonObject goal = goals[0].toObject();
            goal["hidden"] = true;
            goals[0] = goal;
            group["goals"] = goals;
            groups[0] = group;
            d.plan["groups"] = groups;
        });
        QVERIFY(b.left().contains("yum 3/7"));
        QCOMPARE(b.left().value(0), QString("All agents 11/27"));
        QCOMPARE(b.page().last(), QString("DONE 3"));
        b.plan->setShowHidden(true);
        QVERIFY(b.left().contains("yum 7/11"));
        QCOMPARE(b.page().last(), QString("DONE 7"));
    }

    void theFirstTimeWithNothingNeededItIsTheFirstThatWorks()
    {
        Busy b({}, [](FakeDaemon &d) {
            d.plan["waits"] = QJsonArray{};
            d.sessions["jenkins"].state = SessionState::Done;
            d.sessions["helper"].state = SessionState::Running;
            d.sessions["helper"].question.reset();
        });
        QCOMPARE(b.plan->chosen(), QString("yum")); // the plan names it first
    }

    void anEmptyPlanShowsAllAgents()
    {
        Busy b("yum", [](FakeDaemon &d) { d.plan = QJsonObject{{"groups", QJsonArray{}}}; });
        QCOMPARE(b.plan->chosen(), QString("all"));
        QCOMPARE(b.left(), QStringList{"All agents 0/0"});
        QCOMPARE(b.plan->agentPage()->rowCount(), 0);
    }

    void anAgentsNewStateMovesItsLine()
    {
        Busy b("yum");
        Session s = b.env.daemon.sessions.value("yum");
        s.state = SessionState::Failed;
        b.env.daemon.pushSession(s);
        QTRY_COMPARE(b.left().value(3), QString("yum 7/11")); // under "Needs you"
        QCOMPARE(b.plan->chosen(), QString("yum"));
        QVERIFY(b.plan->agentHead().value("line").toString().endsWith("failed"));
    }

    void everyStateSaysWhatItMeansAndNoFigureButCounts()
    {
        Env e;
        e.plan->unfold("s:s-release:upload");
        QCOMPARE(e.plan->counts().value("done").toInt(), 8);
        QCOMPARE(e.plan->counts().value("todo").toInt(), 1);
        QCOMPARE(e.plan->summary(), QString("3 groups \u00b7 5 goals \u00b7 16 steps"));
        QCOMPARE(e.plan->counts().value("running").toInt(), 3);
        QCOMPARE(e.plan->staleLine(), QString("1 said running, its agent stopped"));
        QVERIFY(e.text("design").startsWith("done "));
        QCOMPARE(e.text("tests"), QString("running \u00b7 test writer \u00b7 42 min"));
        QVERIFY(e.text("review").startsWith("waits for you \u00b7 since "));
        QCOMPARE(e.text("checks"), QString("failed"));
        QCOMPARE(e.row("s:s:s-release:upload/checks").value("note").toString(), QString("unit tests (linux) failed"));
        QVERIFY(e.row("s:s:s-release:upload/checks").value("said").toString().startsWith("the agent said done at "));
        QCOMPARE(e.text("docs"), QString("skipped"));
        QCOMPARE(e.text("tag"), QString("to come"));
        QCOMPARE(e.row("s:s:s-release:upload/pr").value("source").toString(), QString("pull request"));
        // Said running, and its agent does not work: not shown as running.
        const QVariantMap stale = e.row("s:a:s-certs/list-1");
        QVERIFY2(stale.value("text").toString().startsWith("said running at "), qPrintable(stale.value("text").toString()));
        QCOMPARE(stale.value("state").toString(), QString("stale"));
        for (int i = 0; i < e.plan->rows()->rowCount(); ++i)
            for (const QVariant &v : e.plan->rows()->at(i)) QVERIFY(!v.toString().contains('%'));
        QVERIFY(e.plan->sinceLine().startsWith("Since you looked 2 hours ago: "));
        QVERIFY(e.plan->sinceLine().contains("1 failed") && e.plan->sinceLine().contains("1 now waits"));
        QCOMPARE(e.plan->waits().size(), 3);
        QCOMPARE(e.plan->notes(), QStringList{"The tags of shop-web could not be read."});
    }

    // What is in work comes before what is finished; finished goals are one line, and those of a day are away.
    void finishedThingsComeAfterAndFold()
    {
        Env e("plan_versions");
        const QStringList keys = e.keys();
        QVERIFY(keys.indexOf("g:g4.13") < keys.indexOf("g:g4.14"));
        QVERIFY(!keys.contains("o:s:s-release:search"));
        QVERIFY(keys.indexOf("g:g4.14") < keys.indexOf("g:g4.12") || !keys.contains("g:g4.12"));
        e.plan->setShowFinished(true);
        QVERIFY(e.keys().contains("o:s:s-release:search"));
        QVERIFY(e.keys().indexOf("g:g4.12") > e.keys().indexOf("g:g4.14"));
        QVERIFY(!e.keys().contains("s:s:s-release:search/s-plan")); // folded to one line
        e.plan->toggle("s:s-release:search");
        QVERIFY(e.keys().contains("s:s:s-release:search/s-plan"));
    }

    void aNewReadingChangesOnlyWhatDiffersAndKeepsWhatIsOpen()
    {
        Env e;
        e.plan->toggle("a:s-upload"); // closed by the owner
        QSignalSpy reset(e.plan->rows(), &QAbstractItemModel::modelReset), inserted(e.plan->rows(), &QAbstractItemModel::rowsInserted),
            removed(e.plan->rows(), &QAbstractItemModel::rowsRemoved), changed(e.plan->rows(), &QAbstractItemModel::dataChanged);
        QJsonObject plan = e.env.daemon.plan;
        QJsonArray groups = plan.value("groups").toArray();
        QJsonObject group = groups.at(0).toObject();
        QJsonArray goals = group.value("goals").toArray();
        QJsonObject goal = goals.at(0).toObject();
        QJsonArray steps = goal.value("steps").toArray();
        QJsonObject step = steps.at(7).toObject();
        step.insert("title", "Tag v4.14.0 after the merge");
        steps.replace(7, step);
        goal.insert("steps", steps);
        goals.replace(0, goal);
        group.insert("goals", goals);
        groups.replace(0, group);
        plan.insert("groups", groups);
        e.env.daemon.plan = plan;
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.row("s:s:s-release:upload/tag").value("title").toString(), QString("Tag v4.14.0 after the merge"));
        QCOMPARE(reset.count() + inserted.count() + removed.count(), 0);
        QCOMPARE(changed.count(), 1);
        QVERIFY(!e.keys().contains("s:a:s-upload/work"));
    }

    // 50 goals with 2000 steps: one changed step is one changed line. A step id that comes twice does no harm.
    void manyStepsStayInPlaceAndAnIdTwiceDoesNoHarm()
    {
        Env e;
        const auto plan = [](int goals, int steps, const QString &title, bool twice) {
            QJsonArray all;
            for (int g = 0; g < goals; ++g) {
                QJsonArray list;
                for (int i = 0; i < steps; ++i)
                    list << QJsonObject{{"id", QString::number(twice && i == 1 ? 0 : i)}, {"title", g == 30 && i == 7 ? title : "step"}, {"state", "todo"}, {"source", "stated"}};
                all << QJsonObject{{"id", "g" + QString::number(g)}, {"title", "goal"}, {"steps", list}, {"total", steps}};
            }
            return QJsonObject{{"groups", QJsonArray{QJsonObject{{"id", "big"}, {"title", "Big"}, {"goals", all}}}}};
        };
        e.env.daemon.plan = plan(50, 40, "before", false);
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.plan->rows()->rowCount(), 1 + 50 * 41);
        QSignalSpy inserted(e.plan->rows(), &QAbstractItemModel::rowsInserted), removed(e.plan->rows(), &QAbstractItemModel::rowsRemoved),
            changed(e.plan->rows(), &QAbstractItemModel::dataChanged);
        e.env.daemon.plan = plan(50, 40, "after", false);
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.row("s:g30/7").value("title").toString(), QString("after"));
        QCOMPARE(changed.count(), 1);
        QCOMPARE(inserted.count() + removed.count(), 0);
        e.env.daemon.plan = plan(1, 3, "x", true);
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.plan->rows()->rowCount(), 5);
        e.env.daemon.plan = plan(1, 1, "x", false);
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.plan->rows()->rowCount(), 3);
        QCOMPARE(e.keys(), (QStringList{"g:big", "o:g0", "s:g0/0"}));
    }

    void whoAndSinceWhenAreTheirOwnParts()
    {
        Env e;
        const QVariantMap running = e.row("s:s:s-release:upload/tests");
        QCOMPARE(running.value("head").toString(), QString("running"));
        QCOMPARE(running.value("who").toString(), QString("test writer"));
        QCOMPARE(running.value("tail").toString(), QString("42 min"));
        QVERIFY(e.row("s:s:s-release:upload/review").value("tail").toString().startsWith("since "));
        e.plan->setClock([] { return QDateTime::fromString("2026-12-24T09:12:20Z", Qt::ISODate); });
        e.plan->refreshTimes();
        QCOMPARE(e.row("s:s:s-release:upload/tests").value("tail").toString(), QString("just now"));
        QJsonObject plan = e.env.daemon.plan;
        QString json = QString::fromUtf8(QJsonDocument(plan).toJson(QJsonDocument::Compact));
        json.replace("\"state\":\"running\",\"title\":\"Read the expiry dates\"", "\"state\":\"waiting\",\"waiting_for\":\"the CA\",\"title\":\"Read the expiry dates\"");
        e.env.daemon.plan = QJsonDocument::fromJson(json.toUtf8()).object();
        e.env.daemon.planChanged();
        QTRY_VERIFY(e.row("s:a:s-certs/list-1").value("text").toString().startsWith("said waiting for the CA"));
    }

    void aCountGoesToTheNextStepOfItsStateAndAClosedGoalSaysWhatIsWrong()
    {
        Env e;
        e.plan->toggle("s:s-release:upload");
        QCOMPARE(e.row("o:s:s-release:upload").value("alerts").toString(), QString("1 failed \u00b7 1 waits for you"));
        const int first = e.plan->next("running");
        QCOMPARE(first, e.plan->rows()->rowOf("s:s:s-release:upload/tests")); // its goal is opened
        QCOMPARE(e.plan->marked(), QString("s:s:s-release:upload/tests"));
        QCOMPARE(e.row("o:s:s-release:upload").value("alerts").toString(), QString());
        const int second = e.plan->next("running");
        QVERIFY(second > first);
        e.plan->next("running");
        QCOMPARE(e.plan->next("running"), first); // round
        QTRY_COMPARE(e.plan->marked(), QString()); // for a moment
    }

    void whatLeadsNowhereSaysSo()
    {
        Env e;
        QCOMPARE(e.plan->waits().at(0).toMap().value("action").toString(), QString()); // its agent is not here
        QCOMPARE(e.plan->waits().at(0).toMap().value("why").toString(), QString("its agent is gone"));
        QCOMPARE(e.plan->waits().at(1).toMap().value("action").toString(), QString("Show"));
        QCOMPARE(e.plan->waits().at(2).toMap().value("action").toString(), QString("Open"));
        QVERIFY(e.plan->changes().at(0).toMap().value("leads").toBool());
        QVERIFY(e.plan->reveal("o:2", "nothing") >= 0); // a hidden goal is shown
        QVERIFY(e.plan->showHidden());
    }

    void aPullRequestOpensItsPanelOnlyWhenTheAgentHoldsThatOne()
    {
        Env e;
        const auto take = [&](const QString &pr) {
            Session s = e.env.daemon.sessions["s3"];
            s.prUrl = pr;
            e.env.daemon.pushSession(s);
            QTRY_COMPARE(e.env.controller.session("s3")->prUrl, pr);
        };
        QString json = QString::fromUtf8(QJsonDocument(e.env.daemon.plan).toJson());
        e.env.daemon.plan = QJsonDocument::fromJson(json.replace("\"s-release\"", "\"s3\"").toUtf8()).object();
        e.env.daemon.planChanged();
        QTRY_VERIFY(e.plan->waits().at(2).toMap().value("session") == "s3");
        QSignalSpy agent(e.plan, &PlanController::agentRequested), link(e.plan, &PlanController::linkRequested);
        take("https://github.com/acme/shop-api/pull/4150");
        e.plan->open("s:s-release:upload", "pr");
        e.plan->open("s:s-release:upload", "checks");
        e.plan->openPull("s3", "https://github.com/acme/shop-api/pull/415");
        QCOMPARE(agent.size(), 0);
        QCOMPARE(link.size(), 3);
        take("https://github.com/acme/shop-api/pull/415");
        e.plan->open("s:s-release:upload", "pr");
        e.plan->open("s:s-release:upload", "checks");
        QCOMPARE(agent.size(), 2);
        QCOMPARE(link.size(), 3);
    }

    // A "seen" sent later would mark changes the owner never saw.
    void aSeenThatFailedIsNotSentAgain()
    {
        Env e;
        e.env.daemon.planSeenFailures = 1;
        e.env.controller.setSection("usage");
        QTRY_COMPARE(e.env.server.countOf("plan.seen"), 1);
        QTest::qWait(300);
        QCOMPARE(e.env.server.countOf("plan.seen"), 1);
    }

    void nothingIsSeenWhenTheLastReadingFailed()
    {
        Env e;
        e.env.daemon.plan = QJsonObject{}; // what comes now cannot be read
        e.env.daemon.planChanged();
        QTRY_VERIFY(!e.plan->problem().isEmpty());
        e.env.controller.setSection("usage");
        QTest::qWait(150);
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
    }

    // What stands in the prompt line would be sent along with the Return.
    void nothingIsTypedOntoTheOwnersHalfTypedLine()
    {
        StubTerminals terminals;
        Env e;
        e.env.controller.question()->setTerminals(&terminals);
        terminals.used.inputAt = QDateTime::currentDateTimeUtc();
        const QString line = "There is a line in its terminal. Nothing was sent.";
        e.plan->ask("s3");
        QCOMPARE(e.plan->askState("s3"), line);
        QCOMPARE(e.env.daemon.planAsks.size(), 0);
        e.env.controller.tell()->send("s3", "bar:s3", "hello");
        QCOMPARE(e.env.controller.tell()->problem("bar:s3"), line);
        QCOMPARE(e.env.daemon.tells.size(), 0);
        // Typed while Core answers.
        terminals.used = {};
        e.plan->ask("s3");
        terminals.used.inputAt = QDateTime::currentDateTimeUtc();
        ++terminals.used.inputs;
        QTRY_COMPARE(e.plan->askState("s3"), line);
        terminals.used = {};
        e.env.controller.tell()->send("s3", "bar:s3", "hello");
        terminals.used.inputAt = QDateTime::currentDateTimeUtc();
        ++terminals.used.inputs;
        QTRY_COMPARE(e.env.controller.tell()->problem("bar:s3"), line);
        QCOMPARE(terminals.all(), QString());
        e.env.controller.question()->setTerminals(nullptr);
    }

    void aReportOfAnAgentRebuildsOnlyWhatItChanges()
    {
        Env e;
        int reads = 0;
        e.plan->setClock([&reads] {
            ++reads;
            return QDateTime::fromString("2026-12-24T09:54:00Z", Qt::ISODate);
        });
        QJsonObject plan = e.env.daemon.plan;
        QString json = QString::fromUtf8(QJsonDocument(plan).toJson());
        json.replace("\"s-release\"", "\"s3\""); // its steps are those of an agent of the demo
        e.env.daemon.plan = QJsonDocument::fromJson(json.toUtf8()).object();
        e.env.daemon.planChanged();
        e.plan->unfold("s:s-release:upload");
        QTRY_COMPARE(e.text("tests"), QString("running \u00b7 test writer \u00b7 42 min"));
        QTest::qWait(250);
        Session s = e.env.daemon.sessions.value("s3");
        reads = 0;
        s.lastMessage = "still at it";
        e.env.daemon.pushSession(s);
        QTest::qWait(150);
        QTest::qWait(250);
        QCOMPARE(reads, 0);
        s.name = "renamed";
        e.env.daemon.pushSession(s);
        QTRY_COMPARE(e.row("o:s:s-release:upload").value("sessions").toList().value(0).toMap().value("name").toString(), QString("renamed"));
        QVERIFY2(reads < 14, qPrintable(QString::number(reads))); // its own lines and what stands above, not all 16
    }

    void aFinishedVersionStaysAsOneLine()
    {
        Env e("plan_versions");
        QVERIFY(e.keys().contains("g:g4.12"));
        QCOMPARE(e.row("g:g4.12").value("title").toString(), QString("Version 4.12"));
        QCOMPARE(e.row("g:g4.12").value("note").toString(), QString("done"));
        QVERIFY(!e.keys().contains("o:s:s-release:search"));
    }

    void answerOnlyWhileTheAgentAsks()
    {
        Env e;
        QJsonObject plan = e.env.daemon.plan;
        plan.insert("waits", QJsonArray{QJsonObject{{"kind", "question"}, {"session_id", "s3"}, {"text", "Which one?"}}});
        e.env.daemon.plan = plan;
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.plan->waits().size(), 1);
        const QVariantMap wait = e.plan->waits().first().toMap();
        QCOMPARE(wait.value("action").toString(), QString());
        QCOMPARE(wait.value("why").toString(), QString("already answered"));
        QCOMPARE(wait.value("since").toString(), QString()); // Core said no time
        Question q;
        q.id = "q1";
        q.kind = "choice";
        e.env.daemon.ask("s3", q);
        QTRY_COMPARE(e.plan->waits().first().toMap().value("action").toString(), QString("Answer"));
    }

    void marksTimesRunnersAndUnknownCounts()
    {
        Env e;
        const auto step = [](const QString &id, const QString &source, const QString &state) {
            return QJsonObject{{"id", id}, {"title", "a\u202Eb"}, {"state", state}, {"source", source}, {"session_id", "s3"},
                               {"said", QJsonObject{{"state", "done"}}}};
        };
        QJsonArray steps{step("c", "check", "running"), step("p", "pull", "running"), step("t", "tag", "running"), step("x", "stated", "running")};
        e.env.daemon.plan = {{"counts", QJsonObject{{"skipped", 1}, {"blocked", 2}}},
                             {"groups", QJsonArray{QJsonObject{{"id", "g"}, {"title", "G"},
                                                              {"goals", QJsonArray{QJsonObject{{"id", "o"}, {"title", "O"}, {"total", 4}, {"done", 0},
                                                                                               {"steps", steps}}}}}}}};
        e.env.daemon.planChanged();
        QTRY_VERIFY(e.plan->rows()->rowOf("s:o/c") >= 0);
        for (const char *id : {"c", "p", "t"}) QCOMPARE(e.row(QString("s:o/") + id).value("who").toString(), QString());
        QVERIFY(e.row("s:o/x").value("who").toString().startsWith("agent "));
        QCOMPARE(e.row("s:o/c").value("title").toString(), QString("a\\u{202e}b"));
        QCOMPARE(e.row("s:o/c").value("said").toString(), QString("the agent said done"));
        QCOMPARE(e.plan->otherCounts(), QString("1 skipped \u00b7 2 blocked"));
    }

    void aPageChangeThatIsNotTheOwnersIsNotSeen()
    {
        Env e;
        e.plan->keepUnseen();
        e.env.controller.selectAgent("s3");
        e.env.controller.setSection("usage");
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
    }

    void thePlanIsReadOnlyWhileShownAndSeenWhenItIsLeft()
    {
        Env e("plan", false);
        QSignalSpy events(e.env.controller.client(), &CoreClient::eventReceived);
        e.env.daemon.planChanged();
        QTRY_VERIFY(!events.isEmpty()); // the app has it
        e.env.controller.setSection("usage");
        QCOMPARE(e.looks(), 0);
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
        e.env.controller.setSection("plan");
        QTRY_COMPARE(e.looks(), 1);
        QTRY_VERIFY(e.plan->loaded());
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
        e.env.controller.selectAgent("s3"); // left
        QTRY_COMPARE(e.env.server.countOf("plan.seen"), 1);
        e.env.daemon.planChanged();
        QTRY_VERIFY(events.size() >= 2);
        e.env.controller.setSection("usage");
        QTRY_COMPARE(e.env.server.countOf("plan.seen"), 1);
        QCOMPARE(e.looks(), 1);
    }

    void aLeftScreenIsNotSeenBeforeItWasRead()
    {
        Env e("plan", false);
        e.env.daemon.planDeferred = true;
        e.env.controller.setSection("plan");
        QTRY_COMPARE(e.looks(), 1);
        e.env.controller.setSection("usage");
        e.env.controller.setSection("plan");
        e.env.controller.setSection("usage");
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
    }

    void aStepOpensWhatItStandsFor()
    {
        Env e;
        e.plan->unfold("s:s-release:upload");
        QSignalSpy agent(e.plan, &PlanController::agentRequested), worker(e.plan, &PlanController::workerRequested),
            link(e.plan, &PlanController::linkRequested);
        // The fixture's agent is not here: nothing to open.
        e.plan->open("s:s-release:upload", "tests");
        QCOMPARE(worker.size(), 0);
        e.plan->open("a:s-certs", "rel");
        QCOMPARE(link.size(), 1);
        QCOMPARE(link[0][0].toString(), QString("https://github.com/acme/shop-api/releases/tag/v4.13.0"));
        // An agent that is gone opens nothing; the pull request is still on GitHub.
        e.plan->open("s:s-release:upload", "design");
        QCOMPARE(agent.size(), 0);
        e.plan->open("s:s-release:upload", "pr");
        QCOMPARE(link.size(), 2);
        QVERIFY(e.plan->reveal("s:s-release:upload", "tag") >= 0);
        QCOMPARE(e.plan->reveal("s:s-release:upload", "nothing") >= 0, true); // its goal
        QCOMPARE(e.plan->reveal("gone", "tag"), -1);
        // With the agent here: its subagent in the workers panel, its pull request in that panel.
        QString json = QString::fromUtf8(QJsonDocument(e.env.daemon.plan).toJson());
        e.env.daemon.plan = QJsonDocument::fromJson(json.replace("\"s-release\"", "\"s3\"").toUtf8()).object();
        e.env.daemon.planChanged();
        QTRY_VERIFY(e.row("s:s:s-release:upload/pr").value("openable").toBool() && e.plan->waits().at(1).toMap().value("session") == "s3");
        e.plan->open("s:s-release:upload", "tests");
        QCOMPARE(worker.size(), 1);
        QCOMPARE(worker[0][0].toString(), QString("s3"));
        QCOMPARE(worker[0][1].toString(), QString("a-12"));
    }

    void askingForThePlanTypesItOnceAndSaysWhyNot()
    {
        Env e;
        e.plan->ask("s3");
        QVERIFY(e.plan->askState("s3").contains("not open"));
        QCOMPARE(e.env.daemon.planAsks.size(), 0);
        StubTerminals terminals;
        e.env.controller.question()->setTerminals(&terminals);
        e.plan->ask("s3");
        e.plan->ask("s3");
        QTRY_COMPARE(e.plan->askState("s3"), QString("Asked."));
        QCOMPARE(e.env.daemon.planAsks.size(), 1);
        QCOMPARE(terminals.all(), QString("\x1b[200~State your plan.\x1b[201~\r"));
        e.env.controller.question()->setTerminals(nullptr);
    }

    void theOwnersAdditionsAreSentAsTheyAreMade()
    {
        Env e;
        e.plan->edit({{"op", "add_goal"}, {"group", "g1"}, {"title", "Ship it"}});
        e.plan->drop("a:s-upload", "o:o:1"); // onto the owner's goal
        e.plan->drop("a:s-certs", "g:o:3");  // into a group
        e.plan->drop("a:s-certs", "o:a:s-certs");
        QTRY_COMPARE(e.env.daemon.planEdits.size(), 3);
        QCOMPARE(e.env.daemon.planEdits[1], (QJsonObject{{"op", "assign"}, {"session_id", "s-upload"}, {"goal", "o:1"}}));
        QCOMPARE(e.env.daemon.planEdits[2], (QJsonObject{{"op", "move"}, {"id", "a:s-certs"}, {"group", "o:3"}}));
        e.env.daemon.planEditFailure = {-32005, "the owner did not make this"};
        e.plan->edit({{"op", "delete"}, {"id", "g1"}});
        QTRY_COMPARE(e.plan->problem(), QString("the owner did not make this"));
    }

    // With the screen closed only the mark is read: no looking, at most once a minute, and not while minimised.
    void theMarkIsReadWithoutLookingAndNotWhileMinimised()
    {
        Env e("plan", false);
        QTRY_COMPARE(e.plan->waitCount(), 3); // at the connection
        QCOMPARE(e.glances(), 1);
        e.plan->setIdleGap(300);
        QSignalSpy events(e.env.controller.client(), &CoreClient::eventReceived);
        e.env.daemon.planChanged();
        e.env.daemon.planChanged();
        QTRY_VERIFY(events.size() >= 2);
        QCOMPARE(e.glances(), 1); // within the minute
        QTRY_COMPARE(e.glances(), 2);
        e.env.controller.setWindowShown(false);
        e.env.daemon.planChanged();
        QTRY_VERIFY(events.size() >= 3);
        QTest::qWait(400); // the gap is over: still nothing
        QCOMPARE(e.glances(), 2);
        e.env.controller.setWindowShown(true);
        QTRY_COMPARE(e.glances(), 3);
        QCOMPARE(e.looks(), 0);
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
        // What the mark read is not what the owner saw.
        e.env.daemon.planDeferred = true;
        e.env.controller.selectAgent("");
        e.env.controller.setSection("plan");
        QTRY_COMPARE(e.looks(), 1);
        e.env.controller.setSection("usage");
        QCOMPARE(e.env.server.countOf("plan.seen"), 0);
    }

    void doneStepsOfAGoalInWorkAreOneLine()
    {
        Env e;
        QCOMPARE(e.row("d:s:s-release:upload").value("title").toString(), QString("3 done"));
        QVERIFY(!e.keys().contains("s:s:s-release:upload/design"));
        QVERIFY(e.plan->reveal("s:s-release:upload", "design") >= 0); // going to one opens them
        QVERIFY(e.keys().contains("s:s:s-release:upload/design"));
        QCOMPARE(e.row("d:s:s-release:upload").value("open").toBool(), true);
        e.plan->unfold("s:s-release:upload"); // and they close again
        QVERIFY(!e.keys().contains("s:s:s-release:upload/design"));
    }

    void askingWhileTheAgentAsksTypesNothing()
    {
        Env e;
        StubTerminals terminals;
        e.env.controller.question()->setTerminals(&terminals);
        e.plan->ask("s2");
        QCOMPARE(e.plan->askState("s2"), QString("The agent asks something. Nothing was sent."));
        QCOMPARE(e.env.daemon.planAsks.size(), 0);
        e.plan->ask("s3");
        QTRY_COMPARE(e.plan->askState("s3"), QString("Asked."));
        e.plan->ask("s3"); // pressed again: it was asked
        QCOMPARE(e.env.daemon.planAsks.size(), 1);
        e.env.controller.question()->setTerminals(nullptr);
    }

    void whatTheAppDoesNotKnowShowsAsItsWord()
    {
        Env e;
        QJsonObject step{{"id", "a"}, {"title", "t"}, {"state", "paused"}, {"source", "calendar"}};
        QJsonObject gone{{"id", "b"}, {"title", "u"}, {"state", "running"}, {"source", "tag"}, {"session_id", "gone"}, {"link", QJsonObject{{"kind", "tag"}, {"text", "v1"}}}};
        e.env.daemon.plan = QJsonObject{
            {"groups", QJsonArray{QJsonObject{{"id", "g"}, {"title", "G"}, {"goals", QJsonArray{QJsonObject{{"id", "x"}, {"title", "X"}, {"total", 2}, {"steps", QJsonArray{step, gone}}}}}}}},
            {"waits", QJsonArray{QJsonObject{{"kind", "deploy"}, {"session_id", "s3"}, {"title", "Ship"}, {"since", "2026-12-24T09:00:00Z"}}}}};
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.row("s:x/a").value("text").toString(), QString("paused"));
        QCOMPARE(e.row("s:x/a").value("source").toString(), QString("calendar"));
        QCOMPARE(e.row("s:x/b").value("openable").toBool(), false);
        const QVariantMap wait = e.plan->waits().at(0).toMap();
        QCOMPARE(wait.value("text").toString(), QString("deploy"));
        QCOMPARE(wait.value("why").toString(), QString());
        e.env.daemon.plan = QJsonObject{{"nothing", "here"}};
        e.env.daemon.planChanged();
        QTRY_COMPARE(e.plan->problem(), QString("The plan could not be read."));
        QCOMPARE(e.row("s:x/a").value("text").toString(), QString("paused")); // what was read stays
    }

    void anOlderCoreShowsNothing()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedPlan("plan"); d.capabilities.removeAll("plan"); });
        QVERIFY(env.connected());
        env.controller.setSection("plan");
        QTest::qWait(100);
        QVERIFY(!env.controller.plan()->supported());
        QCOMPARE(env.server.countOf("plan.get"), 0);
    }
};

QTEST_MAIN(TstPlan)
#include "tst_plan.moc"
