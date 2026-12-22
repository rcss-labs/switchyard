// The app against the REAL switchyard-core (not the fake), driven by scripts/e2e-core.sh, which sets up Core, a private
// tmux server and a fake agent. Without those variables the test skips.
//
// Scenario: create a scratch agent, approve a gated command, open the Diff tab, quit, reopen, and land on the same agent.
#include <QApplication>
#include <QJSEngine>
#include <QProcess>
#include <QQmlEngine>
#include <QQuickItem>
#include <QQuickStyle>
#include <QQuickWidget>
#include <QTemporaryDir>
#include <QtTest>

#include "app/appcontroller.h"
#include "app/mainwindow.h"
#include "app/terminalslot.h"
#include "app/viewstate.h"

using namespace sy;

namespace {
class AllowAll : public AdminAuthenticator {
public:
    void authenticate(Done done) override { done(true, {}); }
};

QList<QQuickItem *> visualItems(QQuickItem *root)
{
    QList<QQuickItem *> out;
    for (auto *child : root->childItems()) { out << child; out << visualItems(child); }
    return out;
}

// One run of the app: controller, saved view and the real window, connected to Core.
struct AppRun {
    AllowAll auth;
    ViewState view;
    AppController controller;
    std::unique_ptr<MainWindow> window;
    AppRun(const QString &ini, const QString &socket) : view(ini)
    {
        controller.setAuthenticator(&auth);
        controller.setViewState(&view);
        controller.client()->setReconnectDelays(50, 200);
        window = std::make_unique<MainWindow>(&controller, &auth);
        window->resize(1360, 860);
        window->show();
        controller.connectToCore(socket);
    }
    bool connected() { return QTest::qWaitFor([&] { return controller.connectionState() == "connected"; }, 10000); }
    bool sceneShows(const QString &text)
    {
        for (auto *item : visualItems(window->quickWidget()->rootObject()))
            if (item->property("text").toString().contains(text)) return true;
        return false;
    }
};

QByteArray tmux(const QStringList &args)
{
    QProcess p;
    p.setProcessChannelMode(QProcess::MergedChannels);
    // Core keeps its tmux server on a socket inside its data dir.
    p.start("tmux", QStringList{"-S", qEnvironmentVariable("SWITCHYARD_DATA_DIR") + "/tmux/server.sock"} + args);
    p.waitForFinished(5000);
    return p.readAllStandardOutput();
}
} // namespace

class TstE2e : public QObject {
    Q_OBJECT
    QTemporaryDir m_dir;
private slots:
    void createApproveDiffQuitReopen()
    {
        const QString socket = qEnvironmentVariable("SWITCHYARD_SOCKET");
        if (socket.isEmpty() || qEnvironmentVariable("SWITCHYARD_DATA_DIR").isEmpty()) QSKIP("run scripts/e2e-core.sh");
        const QString ini = m_dir.filePath("view-state.ini");
        QString id, path, target;
        {
            AppRun run(ini, socket);
            QVERIFY2(run.connected(), "never connected to the real Core");

            // Create a scratch agent the way the New agent dialog does.
            QJSEngine &js = *run.window->quickWidget()->engine(); // the engine the controller answers in
            js.globalObject().setProperty("out", js.newObject());
            auto callback = js.evaluate("(function(ok, r, m) { out.done = true; out.ok = ok; out.id = r ? r.id : ''; out.message = m })");
            run.controller.createAgent({{"name", "e2e-scratch"}, {"workspace", "scratch"}, {"agent", "claude"},
                                        {"policy", run.controller.policyNames().value(0)}, {"host", run.controller.hostNames().value(0)},
                                        {"planFirst", false}, {"firstPrompt", ""}}, callback);
            QVERIFY(QTest::qWaitFor([&] { return js.globalObject().property("out").property("done").toBool(); }, 10000));
            QVERIFY2(js.globalObject().property("out").property("ok").toBool(), qPrintable(js.globalObject().property("out").property("message").toString()));
            id = js.globalObject().property("out").property("id").toString();
            QVERIFY(!id.isEmpty());

            run.controller.openAgent(id, "terminal");
            QVERIFY2(QTest::qWaitFor([&] { return run.controller.selectedAgent().value("state") == "running"; }, 15000),
                     qPrintable("state: " + run.controller.selectedAgent().value("state").toString() + " " + run.controller.selectedAgent().value("failureReason").toString()));
            path = run.controller.selectedAgent().value("path").toString();
            target = run.controller.selectedAgent().value("tmuxTarget").toString();
            QVERIFY(!target.isEmpty());
            QVERIFY(QTest::qWaitFor([&] { return run.window->terminalHost()->hasTerminal(id); }, 15000));
            QVERIFY2(QTest::qWaitFor([&] { return tmux({"capture-pane", "-p", "-t", "=" + target + ":"}).contains("fake agent ready"); }, 15000),
                     qPrintable("state=" + run.controller.selectedAgent().value("state").toString() + " reason=" + run.controller.selectedAgent().value("failureReason").toString() + " target=" + target + " sessions=" + tmux({"list-sessions"}) + " pane=" + tmux({"capture-pane", "-p", "-t", "=" + target + ":"})));

            // A gated command asks; approve it from the app.
            tmux({"send-keys", "-t", "=" + target + ":", "-l", "run curl https://e2e.example/x"});
            tmux({"send-keys", "-t", "=" + target + ":", "Enter"});
            QVERIFY2(QTest::qWaitFor([&] { return run.controller.selectedAgent().value("pendingApprovalCount").toInt() == 1; }, 15000), "no approval arrived");
            QString approvalId;
            run.controller.callRpc("approvals.list", {{"session_id", id}, {"pending_only", true}}, [&](const RpcResult &r) {
                const auto list = r.result.toArray();
                if (!list.isEmpty()) approvalId = list.first().toObject().value("id").toString();
            });
            QVERIFY(QTest::qWaitFor([&] { return !approvalId.isEmpty(); }, 5000));
            // Approving a network host carries a warning, shown in full next to the buttons.
            const QString warning = run.controller.selectedAgent().value("firstApprovalWarning").toString();
            QVERIFY2(!warning.isEmpty(), "Core sent no warning for a network approval");
            QVERIFY2(QTest::qWaitFor([&] { return run.sceneShows(warning); }, 5000), "the warning is not on screen");
            const int pidBefore = run.window->terminalHost()->processId(id);
            auto decided = js.evaluate("(function(ok, r, m) { out.decided = ok; out.decideMessage = m })");
            run.controller.decideApproval(approvalId, "once", "", decided);
            QVERIFY2(QTest::qWaitFor([&] { return js.globalObject().property("out").property("decided").toBool(); }, 15000),
                     qPrintable(js.globalObject().property("out").property("decideMessage").toString()));
            // Core restarts the agent with its conversation: the old tmux session ends, and the terminal view must attach
            // to the new one by itself. The agent then types the nudge, and retries the call.
            QVERIFY2(QTest::qWaitFor([&] { return tmux({"capture-pane", "-p", "-t", "=" + target + ":"}).contains("Retry the same call"); }, 30000), "the agent was not restarted");
            QVERIFY2(QTest::qWaitFor([&] {
                auto *host = run.window->terminalHost();
                return host->hasTerminal(id) && host->processId(id) > 0 && host->processId(id) != pidBefore && host->isProcessAlive(id);
            }, 30000), "the terminal did not re-attach to the restarted agent");
            QTest::qWait(2500); // the nudge is submitted after a short pause
            tmux({"send-keys", "-t", "=" + target + ":", "-l", "run curl https://e2e.example/x"});
            tmux({"send-keys", "-t", "=" + target + ":", "Enter"});
            QVERIFY(QTest::qWaitFor([&] { return tmux({"capture-pane", "-p", "-t", "=" + target + ":"}).contains("ran: curl https://e2e.example/x"); }, 15000));
            QVERIFY(QTest::qWaitFor([&] { return run.controller.selectedAgent().value("pendingApprovalCount").toInt() == 0; }, 5000));

            // What the sandbox cannot cover comes with the session and shows on the Info tab.
            QVERIFY2(QTest::qWaitFor([&] { return !run.controller.selectedAgent().value("knownGaps").toStringList().isEmpty(); }, 10000), "the session has no known_gaps");
            run.controller.openAgent(id, "info");
            QVERIFY(QTest::qWaitFor([&] { return run.sceneShows("Not covered by the sandbox"); }, 5000));
            // The method for the New agent dialog: either it answers with a list, or Core is older and says "method not found".
            std::optional<RpcResult> gaps;
            run.controller.callRpc("policies.known_gaps", {{"agent", "claude"}}, [&](const RpcResult &r) { gaps = r; });
            QVERIFY(QTest::qWaitFor([&] { return gaps.has_value(); }, 5000));
            QVERIFY2(gaps->ok ? gaps->result.isArray() : gaps->errorCode == error_code::MethodNotFound, qPrintable(QString::number(gaps->errorCode) + " " + gaps->errorMessage));
            qInfo() << "policies.known_gaps:" << (gaps->ok ? "supported" : "method not found");

            // A change in the scratch folder shows in the Diff tab.
            QFile changed(path + "/e2e-change.txt");
            QVERIFY(changed.open(QIODevice::WriteOnly));
            changed.write("hello from the agent\n");
            changed.close();
            run.controller.openAgent(id, "diff");
            QVERIFY2(QTest::qWaitFor([&] { return run.sceneShows("e2e-change.txt"); }, 10000), "the diff does not show the change");
            QTest::qWait(300);
            run.view.sync();
        } // quit: the window and controller are gone, the agent keeps running in tmux

        QVERIFY2(tmux({"capture-pane", "-p", "-t", "=" + target + ":"}).contains("ran: curl"), "closing the app ended the agent");

        AppRun again(ini, socket);
        QVERIFY(again.connected());
        QVERIFY2(QTest::qWaitFor([&] { return again.controller.selectedAgentId() == id; }, 10000),
                 qPrintable("selected: " + again.controller.selectedAgentId()));
        QCOMPARE(again.controller.tabFor(id), QString("diff"));
        QVERIFY2(QTest::qWaitFor([&] { return again.sceneShows("e2e-change.txt"); }, 10000), "the Diff tab did not come back");
        QCOMPARE(again.controller.selectedAgent().value("state").toString(), QString("running"));

        // A plan-first agent stays gated until its plan is approved; the plan tab's Approve button is reachable meanwhile.
        {
            QJSEngine &pj = *again.window->quickWidget()->engine();
            pj.globalObject().setProperty("pl", pj.newObject());
            auto planCb = pj.evaluate("(function(ok, r, m) { pl.done = true; pl.ok = ok; pl.id = r ? r.id : ''; pl.message = m })");
            again.controller.createAgent({{"name", "e2e-plan"}, {"workspace", "scratch"}, {"agent", "claude"}, {"policy", again.controller.policyNames().value(0)},
                                          {"host", again.controller.hostNames().value(0)}, {"planFirst", true}, {"firstPrompt", "add a feature"}}, planCb);
            QVERIFY(QTest::qWaitFor([&] { return pj.globalObject().property("pl").property("done").toBool(); }, 10000));
            QVERIFY2(pj.globalObject().property("pl").property("ok").toBool(), qPrintable(pj.globalObject().property("pl").property("message").toString()));
            const QString planId = pj.globalObject().property("pl").property("id").toString();
            again.controller.openAgent(planId, "plan");
            QVERIFY2(QTest::qWaitFor([&] { return again.controller.selectedAgent().value("waitingReason") == "plan_ready"; }, 20000), "the plan never became ready");
            QVERIFY(again.controller.selectedAgent().value("planFirst").toBool() && !again.controller.selectedAgent().value("planApproved").toBool());
            QVERIFY(QTest::qWaitFor([&] { return again.sceneShows("do the thing"); }, 10000));
            auto approveButton = [&]() -> QQuickItem * { for (auto *i : visualItems(again.window->quickWidget()->rootObject())) if (i->objectName() == "approvePlan") return i; return nullptr; };
            QVERIFY(approveButton() && approveButton()->isEnabled());
            QMetaObject::invokeMethod(approveButton(), "clicked");
            QVERIFY2(QTest::qWaitFor([&] { return again.controller.selectedAgent().value("planApproved").toBool(); }, 10000), "approving the plan did not set plan_approved");
        }

        // A session that cannot be prepared ends failed, and the app shows Core's whole reason with Retry.
        QJSEngine &js = *again.window->quickWidget()->engine();
        js.globalObject().setProperty("bad", js.newObject());
        auto callback = js.evaluate("(function(ok, r, m) { bad.done = true; bad.ok = ok; bad.id = r ? r.id : ''; bad.message = m })");
        again.controller.createAgent({{"name", "e2e-bad"}, {"workspace", "worktree"}, {"repoPath", "/nonexistent/repo"}, {"branch", "e2e/bad"}, {"baseBranch", "main"},
                                      {"agent", "claude"}, {"policy", again.controller.policyNames().value(0)}, {"host", again.controller.hostNames().value(0)}}, callback);
        QVERIFY(QTest::qWaitFor([&] { return js.globalObject().property("bad").property("done").toBool(); }, 10000));
        const QString badId = js.globalObject().property("bad").property("id").toString();
        if (!js.globalObject().property("bad").property("ok").toBool()) {
            qInfo() << "creating a bad worktree is refused up front:" << js.globalObject().property("bad").property("message").toString();
        } else {
            again.controller.openAgent(badId, "terminal");
            QVERIFY2(QTest::qWaitFor([&] { return again.controller.selectedAgent().value("state") == "failed"; }, 15000), "the bad session never failed");
            const QString reason = again.controller.selectedAgent().value("failureReason").toString();
            QVERIFY2(!reason.isEmpty(), "a failed session has no failure_reason");
            qInfo() << "failure_reason:" << reason;
            QVERIFY(QTest::qWaitFor([&] { return again.sceneShows(reason); }, 5000));
            // An agent that never started can be discarded, also a worktree one: use the button the app offers.
            auto *button = [&]() -> QQuickItem * { for (auto *i : visualItems(again.window->quickWidget()->rootObject())) if (i->objectName() == "failureDiscard") return i; return nullptr; }();
            QVERIFY(button && button->isVisible());
            std::optional<RpcResult> discarded;
            again.controller.callRpc("sessions.discard", {{"id", badId}}, [&](const RpcResult &r) { discarded = r; });
            QVERIFY(QTest::qWaitFor([&] { return discarded.has_value(); }, 5000));
            QVERIFY2(discarded->ok, qPrintable(discarded->errorMessage));
        }
    }
};

int main(int argc, char **argv)
{
    qputenv("QT_QUICK_BACKEND", "software");
    QApplication app(argc, argv);
    QIcon::setFallbackThemeName(QStringLiteral("breeze"));
    QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));
    registerSwitchyardQmlTypes();
    TstE2e test;
    return QTest::qExec(&test, argc, argv);
}
#include "tst_e2e.moc"
