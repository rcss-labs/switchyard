#include "fakedaemon.h"

#include <cmath>

#include <QJsonArray>
#include <QJsonDocument>
#include <QSet>
#include <QTimer>
#include <QUuid>

using namespace sy;

namespace {
QJsonArray toArray(const auto &container)
{
    QJsonArray a;
    for (const auto &item : container) a.append(item.toJson());
    return a;
}
FakeReply sessionReply(const Session &s) { return FakeReply::ok(s.toJson()); }
FakeReply notFound(const QString &what) { return FakeReply::error(error_code::NotFound, what + " not found"); }
} // namespace

static QJsonObject demoWorker(const QString &id, const QString &parent, const QString &kind, const QString &title, const QString &state,
                              const QDateTime &started, const QString &activity = {}, const QString &model = "claude-sonnet-5-6")
{
    auto text = [](const QString &v) { return v.isEmpty() ? QJsonValue(QJsonValue::Null) : QJsonValue(v); };
    const bool live = state == "running" || state == "waiting";
    return {{"id", id}, {"parent", text(parent)}, {"kind", kind}, {"title", title}, {"role", text(kind == "subagent" ? "general-purpose" : QString())},
            {"model", text(kind == "command" ? QString() : model)}, {"state", state}, {"started_at", formatTime(started)},
            {"ended_at", live || state == "stopped" ? QJsonValue(QJsonValue::Null) : QJsonValue(formatTime(started.addSecs(95)))},
            {"activity", text(activity)}};
}

static QJsonObject demoMain(const Session &s)
{
    const QString state = s.state == SessionState::WaitingOnMe ? "waiting" : s.state == SessionState::Running ? "running"
                          : s.state == SessionState::Failed ? "failed" : "done";
    return demoWorker("main", {}, "main", "Main agent", state, s.createdAt, {}, "claude-opus-5-5");
}

/// The main agent and `count` workers: a few with their own, the rest mostly finished, like a long day's work.
static QJsonArray demoWorkers(const Session &session, int count)
{
    const auto now = QDateTime::currentDateTimeUtc();
    QJsonArray out{demoMain(session)};
    const QStringList jobs{"Side panel in the KDE app", "Side panel in the GNOME app", "Read the CLI logs", "Draw the diagram",
                           "Review the changes", "Check the documentation", "Look for the failing test"};
    const QStringList activities{"Editing AgentPage.qml", "Running the tests", "Reading the design", "Searching the code"};
    for (int i = 1; i <= count; ++i) {
        // The newest few are at work; with five, two of them run and each way of ending is there once.
        QString state = i > count - 3 ? "running" : "done", parent = "main", kind = "subagent";
        if (count == 5) state = QStringList{"done", "running", "failed", "running", "stopped"}.at(i - 1);
        else if (i % 11 == 0) state = "failed";
        else if (i % 13 == 0) state = "stopped";
        if (count == 5 && i == 4) parent = "w2";
        else if (count > 5 && i % 7 == 0) parent = QString("w%1").arg(i - 1);
        if (i % 5 == 0) kind = "command";
        const QString title = kind == "command" ? "scripts/container-test.sh --critical" : jobs.at((i - 1) % jobs.size());
        out << demoWorker(QString("w%1").arg(i), parent, kind, title, state, now.addSecs(-30 * (count - i + 1) - 10),
                          state == "running" ? activities.at(i % activities.size()) : QString());
    }
    return out;
}

FakeDaemon::FakeDaemon(FakeServer &server, QObject *parent) : QObject(parent), m_server(server)
{
    for (const char *name : {"jira", "github", "slack", "onepassword", "yumdrake", "yumdrake_agents"}) connectors.insert(name, connectorEntry(name, "not_set"));
    Host local;
    local.name = "local";
    local.status = HostStatus::Connected;
    hosts.insert(local.name, local);
    update.currentVersion = "0.1.0";
    install();
}

void FakeDaemon::pushSession(const Session &s)
{
    sessions.insert(s.id, s);
    m_server.pushEvent({{"type", "session_changed"}, {"data", s.toJson()}});
}

void FakeDaemon::setState(const QString &id, SessionState state, std::optional<WaitingReason> reason)
{
    auto s = sessions.value(id);
    s.state = state;
    s.waitingReason = reason;
    if (state == SessionState::Done) s.endedAt = QDateTime::currentDateTimeUtc();
    pushSession(s);
}

void FakeDaemon::ask(const QString &id, const Question &question, const QList<Question> &then)
{
    nextQuestions[id] = then;
    Session s = sessions.value(id);
    s.state = SessionState::WaitingOnMe;
    s.question = question;
    s.waitingReason = question.kind == "message" ? WaitingReason::Question : WaitingReason::Terminal;
    pushSession(s);
}

void FakeDaemon::finishTurn(const QString &id, const QString &saying)
{
    Session s = sessions.value(id);
    s.state = SessionState::WaitingOnMe;
    s.waitingReason = WaitingReason::Question;
    s.question.reset();
    s.lastMessage = saying;
    pushSession(s);
}

QJsonObject FakeDaemon::connectorEntry(const QString &name, const QString &state)
{
    QJsonObject e{{"name", name}, {"is_set", state != "not_set"}, {"state", state}};
    // AWS has no account, place or permissions of its own.
    if (name == "aws") {
        if (state == "refused") e["problem"] = "The SSO login is expired.";
        if (state == "unreachable") e["problem"] = "AWS cannot be reached.";
        return e;
    }
    const QDateTime now = QDateTime::currentDateTimeUtc();
    const bool yumdrake = name.startsWith("yumdrake");
    const QString title = name == "jira" ? "Jira" : name == "github" ? "GitHub" : name == "slack" ? "Slack" : yumdrake ? "Yumdrake" : "1Password";
    const QString account = name == "jira" || name == "yumdrake" ? "Sam Example" : name == "github" ? "sam-example" : name == "slack" ? "sam"
        : yumdrake ? "deploy-bot" : "service account";
    const QString place = name == "jira" ? "acme.atlassian.net" : name == "github" ? "github.com" : name == "slack" ? "Acme workspace"
        : yumdrake ? "yum.example.com" : "3 vaults";
    auto at = [](const QDateTime &when) { return when.toString(Qt::ISODate); };
    if (state == "connected" || state == "incomplete") {
        e["account"] = account;
        e["place"] = place;
        e["checked_at"] = at(now);
        if (yumdrake) e["access"] = "read_only";
        e["worked_at"] = at(state == "connected" ? now : now.addSecs(-7200));
    }
    if (state == "refused") e["problem"] = name == "jira" ? "Jira no longer accepts this email and token." : title + " no longer accepts this token.";
    if (state == "incomplete")
        e["missing"] = yumdrake ? QJsonArray{"view_logs"} : name == "slack" ? QJsonArray{"search:read", "todos:read"} : name == "github" ? QJsonArray{"repo"} : QJsonArray{"read:jira-work"};
    if (state == "unreachable") {
        e["problem"] = title + " cannot be reached.";
        e["worked_at"] = at(now.addSecs(-7200));
    }
    return e;
}

void FakeDaemon::reinstallConnect() { m_server.setHandler("connectors.connect", m_connect); }

void FakeDaemon::setConnector(const QJsonObject &entry)
{
    connectors.insert(entry.value("name").toString(), entry);
    m_server.pushEvent({{"type", "connectors_changed"}, {"data", QJsonObject()}});
}

void FakeDaemon::seedQuestions()
{
    const auto now = QDateTime::currentDateTimeUtc();
    int age = 0;
    auto add = [&](const QString &id, const QString &name, std::optional<Question> question, const QString &last = {},
                   AgentKind agent = AgentKind::Claude) {
        Session x;
        x.id = id;
        x.name = name;
        x.agent = agent;
        x.host = "local";
        x.workspaceKind = WorkspaceKind::Scratch;
        x.path = "/home/sam/switchyard/scratch/" + id;
        x.state = SessionState::WaitingOnMe;
        x.waitingReason = question && question->kind != "message" ? WaitingReason::Terminal : WaitingReason::Question;
        x.question = question;
        x.lastMessage = last;
        x.createdAt = now.addSecs(-60 * ++age);
        sessions.insert(id, x);
    };
    auto permission = [](const QString &id, const QString &title, const QString &text, const QString &detail) {
        Question q;
        q.id = id; q.kind = "permission"; q.title = title; q.text = text; q.detail = detail; q.yesNo = true;
        return q;
    };
    auto choice = [](const QString &id, const QList<ChoiceQuestion> &questions) {
        Question q;
        q.id = id; q.kind = "choice"; q.title = q.text = questions.first().question; q.questions = questions;
        return q;
    };
    add("q-command", "Create the dev DocumentDB cluster", permission("qc", "Wants to run a command", "Create the DocumentDB cluster in the dev account",
        "aws docdb create-db-cluster --db-cluster-identifier dev-docdb --engine docdb --profile dev --region eu-west-1"));
    add("q-edit", "Raise the node group size", permission("qe", "Wants to edit a file", "Wants to edit a file", "/home/sam/IdeaProjects/infra/envs/dev/eks.tf"));
    const ChoiceQuestion database{"Which database should the dev environment use?", "Database", false,
        {{"DocumentDB", "Managed, the same API as today"}, {"MongoDB Atlas", "Managed by MongoDB, needs a new account"}, {"Keep the EC2 instance", "Nothing moves"}}};
    add("q-choice", "Move dev Mongo", choice("q1c", {database}));
    const ChoiceQuestion region{"Which region should the cluster be in?", "Region", false,
        {{"eu-west-1", "Where the rest of dev runs"}, {"eu-central-1", "Nearer to the team"}}};
    const ChoiceQuestion extras{"What should be added with it?", "Extras", true,
        {{"CloudWatch alarms", "CPU, memory and connections"}, {"Daily backups", "Kept for 7 days"}, {"Audit logs", ""}}};
    add("q-choices", "Set up the cluster", choice("q2c", {region, extras}));
    Question plan;
    plan.id = "qp"; plan.kind = "plan"; plan.title = "Has a plan for you";
    plan.text = "1. Build the agent images with the new CA bundle, tagged 2026-12.\n2. Point one pod template at the new image and run the smoke job.\n"
                "3. Switch the other templates, one at a time.\n4. Remove the old certificate from the bundle after a week.\n\n"
                "Nothing is changed in prod before step 3, and each step can be undone by pointing the template back.";
    add("q-plan", "Rotate the Jenkins certificates", plan);
    Question message;
    message.id = "qm"; message.kind = "message"; message.title = "Should I apply it to the dev account now?"; message.yesNo = true;
    message.text = "I added the alarm to modules/network/alarms.tf. It fires when ErrorPortAllocation is above 0 for five minutes, and sends to the on-call SNS topic.\n\n"
                   "terraform validate passes. Should I apply it to the dev account now?";
    add("q-message", "Add the NAT gateway alarm", message);
    add("q-finished", "Tag the EBS volumes", std::nullopt, "All 41 volumes in the dev account have the Owner and Env tags now.\n\n"
        "Two snapshots had no volume any more; I listed them in notes/orphans.md and left them alone.");
    QStringList script;
    for (int i = 1; i <= 14; ++i)
        script << QString("aws s3 sync ./build/site-%1 s3://acme-static-%1.example.com --delete --cache-control max-age=300 --profile dev --region eu-west-1").arg(i);
    add("q-long", "Publish every static site", permission("ql", "Wants to run a command", "Publish all fourteen sites", script.join(" && \\\n")));
    Question fetch = permission("q13", "Wants to use WebFetch", "Read the provider's changelog",
        R"({"url": "https://registry.terraform.io/providers/hashicorp/aws/latest/docs"})");
    fetch.from = "Explore";
    fetch.count = 3;
    add("q-many", "Check the module docs", fetch);
    add("q-failed", "Restart the staging runner", permission("qf", "Wants to run a command", "Restart the runner", "kubectl -n ci rollout restart deploy/runner"));
    add("q-elsewhere", "Open in another window", permission("qw", "Wants to run a command", "List the clusters", "aws eks list-clusters --profile dev --region eu-west-1"),
        {}, AgentKind::Codex);
    sessions["q-elsewhere"].terminal = TerminalStatus::Elsewhere;
    failingAnswers << "q-failed";
}

void FakeDaemon::seedProjects()
{
    const QString infra = "/home/sam/IdeaProjects/infra", shop = "/home/sam/IdeaProjects/shop-api";
    const QMap<QString, QString> folders{{"s1", infra}, {"s2", infra}, {"s3", shop}, {"s4", shop}, {"s5", infra}, {"s6", shop}};
    for (auto it = folders.cbegin(); it != folders.cend(); ++it)
        if (sessions.contains(it.key())) sessions[it.key()].repoPath = it.value();
    if (sessions.contains("s2")) sessions["s2"].pinned = true;
    projectColors = {{infra, "blue"}, {shop, "purple"}};
}

void FakeDaemon::wantTerminal(const QString &sessionId)
{
    offered.insert(sessionId);
    auto s = sessions.value(sessionId);
    s.terminal = TerminalStatus::Wanted;
    pushSession(s);
    m_server.pushEvent({{"type", "terminal_wanted"}, {"data", QJsonObject{{"session_id", sessionId}}}});
}

void FakeDaemon::offerUpdate(const QString &version, const QString &notes, const QString &url)
{
    sy::AvailableUpdate a;
    a.version = version;
    a.notes = notes;
    a.url = url.endsWith("/v") ? url + version : url;
    a.publishedAt = QDateTime::currentDateTimeUtc();
    a.size = 48 * 1024 * 1024;
    update.available = a;
    update.phase = UpdatePhase::Idle;
    update.error.clear();
    pushUpdate();
}

void FakeDaemon::pushUpdate() { m_server.pushEvent({{"type", "update_changed"}, {"data", update.toJson()}}); }

void FakeDaemon::pushNotice(const QString &kind, const QString &title, const QString &body, const QString &sessionId, const QString &questionId)
{
    QJsonObject data{{"kind", kind}, {"title", title}, {"body", body}, {"session_id", sessionId.isEmpty() ? QJsonValue() : QJsonValue(sessionId)}};
    if (!questionId.isEmpty()) data.insert("question_id", questionId);
    m_server.pushEvent({{"type", "notice"}, {"data", data}});
}

void FakeDaemon::stepInstall(int percent)
{
    if (update.phase != UpdatePhase::Downloading) return;
    update.progress = percent;
    pushUpdate();
    if (percent < 100) {
        QTimer::singleShot(updateStepMs, this, [this, percent] { stepInstall(percent + 25); });
        return;
    }
    update.phase = UpdatePhase::Installing;
    update.progress = -1;
    pushUpdate();
    if (installOutcome != "hold") QTimer::singleShot(updateStepMs, this, [this] { finishInstall(installOutcome == "success"); });
}

void FakeDaemon::finishInstall(bool success)
{
    if (!success) {
        update.phase = UpdatePhase::Idle;
        update.error = "The password prompt was cancelled, so nothing was installed.";
        pushUpdate();
        return;
    }
    // The installer replaces Core: the connection drops, and the new Core answers as the new version.
    update.currentVersion = update.available ? update.available->version : update.currentVersion;
    update.available.reset();
    update.phase = UpdatePhase::Idle;
    update.progress = -1;
    update.error.clear();
    m_server.close();
    if (restartGapMs <= 0) m_server.listen();
    else QTimer::singleShot(restartGapMs, this, [this] { m_server.listen(); });
}

FakeReply FakeDaemon::withSession(const QJsonObject &params, const std::function<FakeReply(Session &)> &then)
{
    const QString id = params.value("id").toString();
    if (!sessions.contains(id)) return notFound("agent " + id);
    return then(sessions[id]);
}

void FakeDaemon::install()
{
    auto &s = m_server;
    installFollow();
    installCare();
    installWatch();
    installPlan();
    install019();
    installCopies();
    installInsight();
    installServers();
    installRoutines();
    installKinds();
    installCalendar();
    installBoards();
    installSwitch();
    s.setHandler("system.ping", [this](const QJsonObject &) {
        QJsonObject out{{"version", "0.1.0-fake"}};
        if (!capabilities.isEmpty()) out.insert("capabilities", QJsonArray::fromStringList(capabilities));
        return FakeReply::ok(out);
    });
    s.setHandler("events.subscribe", [](const QJsonObject &) { return FakeReply::ok(); });
    s.setHandler("terminals.register", [this](const QJsonObject &p) {
        if (!capabilities.contains("direct_terminal")) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        registered << p;
        const QString onScreen = p.value("on_screen").toString();
        if (offerOnScreen && !onScreen.isEmpty() && sessions.contains(onScreen) && !offered.contains(onScreen)) {
            const auto st = sessions.value(onScreen).state;
            // An agent nobody used for days is not brought back for being looked at.
            const bool asleep = unusedForDays(sessions.value(onScreen), QDateTime::currentDateTimeUtc());
            if (!asleep && sessions.value(onScreen).terminal != TerminalStatus::Elsewhere && (st == SessionState::Running || st == SessionState::WaitingOnMe)) {
                offered.insert(onScreen);
                QTimer::singleShot(0, this, [this, onScreen] { m_server.pushEvent({{"type", "terminal_wanted"}, {"data", QJsonObject{{"session_id", onScreen}}}}); });
            }
        }
        return FakeReply::ok();
    });
    s.setHandler("runs.stop_all", [this](const QJsonObject &p) {
        if (!capabilities.contains("direct_terminal")) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        stopAllCalls << p;
        if (stopAllDefer) return FakeReply::defer();
        int live = 0;
        for (auto it = runLinks.begin(); it != runLinks.end(); ++it)
            if (it.value()) { m_server.notify(it.value(), "stop"); ++live; }
        return live ? FakeReply::defer() : FakeReply::ok(QJsonObject{{"stopped", 0}, {"remaining", 0}});
    });
    s.setHandler("runs.claim", [this](const QJsonObject &p) {
        if (!capabilities.contains("direct_terminal")) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        claims << p;
        runLinks.insert(p.value("session_id").toString(), m_server.callerSocket());
        return FakeReply::ok(launch);
    });
    s.setHandler("runs.started", [this](const QJsonObject &p) { startedRuns << p; return FakeReply::ok(); });
    s.setHandler("runs.exited", [this](const QJsonObject &p) {
        exitedRuns << p;
        runLinks.remove(p.value("session_id").toString());
        bool anyLive = false;
        for (const auto &l : std::as_const(runLinks)) anyLive |= !l.isNull();
        if (!anyLive) m_server.release("runs.stop_all", FakeReply::ok(QJsonObject{{"stopped", exitedRuns.size()}, {"remaining", 0}}));
        return FakeReply::ok();
    });
    s.setHandler("sessions.continue", [this](const QJsonObject &p) {
        if (!capabilities.contains("direct_terminal")) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        continueCalls << p;
        return withSession(p, [this](Session &x) {
            if (x.waitingReason != WaitingReason::Interrupted) return FakeReply::error(error_code::Conflict, "not interrupted");
            x.state = SessionState::Running; x.waitingReason.reset(); x.interruption.reset(); x.terminal = TerminalStatus::Wanted; pushSession(x);
            return sessionReply(x);
        });
    });
    // ---- agents ----
    s.setHandler("sessions.list", [this](const QJsonObject &) { return FakeReply::ok(toArray(sessions)); });
    s.setHandler("sessions.get", [this](const QJsonObject &p) { return withSession(p, sessionReply); });
    s.setHandler("sessions.create", [this](const QJsonObject &p) {
        creates << p;
        if (createFailures.contains(p.value("source_item_id").toString()))
            return FakeReply::error(error_code::Conflict, createRefusal);
        Session n;
        n.id = QStringLiteral("s%1").arg(m_nextId++);
        const auto ws = p.value("workspace").toObject();
        n.name = p.value("name").toString("Untitled agent");
        n.agent = fromWire<AgentKind>(p.value("agent").toString()).value_or(settings.defaultAgent);
        n.host = p.value("host").toString("local");
        n.workspaceKind = fromWire<WorkspaceKind>(ws.value("kind").toString()).value_or(WorkspaceKind::Scratch);
        n.repoPath = ws.value("repo_path").toString();
        n.branch = ws.value("branch").toString(n.workspaceKind == WorkspaceKind::Worktree ? "scratch/new" : "");
        n.path = n.workspaceKind == WorkspaceKind::Folder ? ws.value("path").toString() : "/tmp/switchyard/" + n.id;
        n.sourceItemId = p.value("source_item_id").toString();
        lastCreate = p;
        n.state = SessionState::Preparing;
        n.createdAt = QDateTime::currentDateTimeUtc();
        sessions.insert(n.id, n);
        if (inbox.contains(n.sourceItemId)) inbox[n.sourceItemId].sessionId = n.id;
        if (createSilent) return FakeReply::defer();
        return sessionReply(n);
    });
    s.setHandler("sessions.answer", [this](const QJsonObject &p) {
        if (!answersMethod) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        if (p.value("id").toString().isEmpty()) return FakeReply::error(error_code::InvalidParams, "missing id");
        if (answerFailure) {
            const auto failure = *answerFailure;
            answerFailure.reset();
            return FakeReply::error(failure.first, failure.second);
        }
        return withSession(p, [this, p](Session &x) {
            const QString question = p.value("question_id").toString();
            if (failingAnswers.contains(x.id)) return FakeReply::error(error_code::Internal, "the agent's hook did not answer");
            if (!question.isEmpty() && (!x.question || x.question->id != question))
                return FakeReply::error(error_code::QuestionGone, "that question is not open any more");
            answers << p;
            const QJsonObject answer = p.value("answer").toObject();
            const bool codex = x.agent == AgentKind::Codex, typedAnyway = !x.question || x.question->kind == "message";
            const bool text = answer.contains("text");
            const QJsonObject enter{{"key", "enter"}};
            QJsonArray steps;
            const bool byApi = x.agent == fromWire<AgentKind>("opencode") && !typedAnyway; // posted to its server: no keys
            if (answer.contains("in_terminal") || byApi) {
            } else if (typedAnyway) {
                const QString said = text ? answer.value("text").toString() : answer.contains("no") ? "no" : "yes";
                steps = {QJsonObject{{"paste", said}}, enter};
            } else if (text) {
                if (codex) steps << QJsonObject{{"key", "escape"}};
                steps << QJsonObject{{"wait", "prompt"}} << QJsonObject{{"paste", answer.value("text")}} << enter;
            } else if (codex) {
                steps = {QJsonObject{{"key", answer.contains("no") ? "escape" : "y"}}};
            }
            // The question is gone once the reply is out, and the next one follows.
            QTimer::singleShot(0, this, [this, id = x.id, wasDialog = x.question && x.question->kind != "message", text] {
                Session s = sessions.value(id);
                if (!s.question && s.state != SessionState::WaitingOnMe) return;
                s.question.reset();
                if (!nextQuestions[id].isEmpty()) {
                    auto rest = nextQuestions[id];
                    const Question next = rest.takeFirst();
                    return ask(id, next, rest);
                }
                s.state = SessionState::Running;
                s.waitingReason.reset();
                pushSession(s);
                if (text && wasDialog && !holdsPrompt) finishTurn(id, "Stopped.");
            });
            return FakeReply::ok(QJsonObject{{"type", steps}});
        });
    });
    auto colorList = [this] {
        QJsonArray list;
        for (auto it = projectColors.cbegin(); it != projectColors.cend(); ++it) list << QJsonObject{{"path", it.key()}, {"color", it.value()}};
        return FakeReply::ok(list);
    };
    s.setHandler("sessions.pin", [this](const QJsonObject &p) {
        if (!projectsMethod) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        pins << p;
        return withSession(p, [this, p](Session &x) {
            x.pinned = p.value("pinned").toBool();
            pushSession(x);
            return sessionReply(x);
        });
    });
    s.setHandler("projects.list", [this, colorList](const QJsonObject &) {
        return projectsMethod ? colorList() : FakeReply::error(error_code::MethodNotFound, "unknown method");
    });
    s.setHandler("projects.set_color", [this, colorList](const QJsonObject &p) {
        if (!projectsMethod) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        colorCalls << p;
        static const QStringList colors{"blue", "purple", "pink", "yellow", "green", "brown", "indigo", "grey"};
        const QString color = p.value("color").toString();
        if (!p.value("color").isString()) projectColors.remove(p.value("path").toString());
        else if (!colors.contains(color)) return FakeReply::error(error_code::InvalidParams, "unknown colour");
        else projectColors.insert(p.value("path").toString(), color);
        m_server.pushEvent({{"type", "projects_changed"}, {"data", QJsonObject()}});
        return colorList();
    });
    s.setHandler("sessions.attach_command", [this](const QJsonObject &p) {
        if (!sessions.contains(p.value("id").toString())) return notFound("agent");
        return FakeReply::ok(QJsonObject{{"argv", QJsonArray::fromStringList(attachArgv)}});
    });
    s.setHandler("workspace.suggest", [this](const QJsonObject &p) {
        if (!suggestMethod) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        suggestAsked << p;
        QJsonObject answer = noSuggestion;
        if (p.contains("source_item_id")) {
            if (!inbox.contains(p.value("source_item_id").toString())) return notFound("inbox item");
            if (suggestions.contains(p.value("source_item_id").toString())) answer = suggestions.value(p.value("source_item_id").toString());
        } else {
            const QString text = p.value("text").toString().toLower();
            for (auto it = suggestions.begin(); it != suggestions.end(); ++it)
                if (!it.key().isEmpty() && text.contains(it.key().toLower())) { answer = it.value(); break; }
        }
        if (!settings.suggestWorkspace && answer.value("method").toString() != "link") answer = noSuggestion;
        return suggestDeferred ? FakeReply::defer() : FakeReply::ok(answer);
    });
    s.setHandler("sessions.retry", [this](const QJsonObject &p) {
        lastRetry = p;
        return withSession(p, [this](Session &x) {
            x.failureReason.clear();
            x.state = SessionState::Running;
            pushSession(x);
            return sessionReply(x);
        });
    });
    s.setHandler("sessions.finish", [this](const QJsonObject &p) {
        return withSession(p, [this](Session &x) {
            x.state = x.workspaceKind == WorkspaceKind::Scratch ? SessionState::Done : SessionState::Review;
            x.pinned = false;
            x.endedAt = QDateTime::currentDateTimeUtc();
            pushSession(x);
            return FakeReply::ok(QJsonObject{{"session", x.toJson()}, {"warnings", QJsonArray{"Obsidian export directory not set"}}});
        });
    });
    s.setHandler("sessions.graduate", [this](const QJsonObject &p) {
        return withSession(p, [this, p](Session &x) {
            x.workspaceKind = WorkspaceKind::Folder;
            x.graduatedTo = p.value("destination").toString(settings.graduateRoot + "/graduated");
            pushSession(x);
            return sessionReply(x);
        });
    });
    s.setHandler("sessions.discard", [this](const QJsonObject &p) {
        const QString id = p.value("id").toString();
        const auto it = sessions.find(id);
        if (it == sessions.end()) return notFound("agent");
        // Scratch agents, and any agent that never started (failed while preparing).
        const bool neverStarted = it->state == SessionState::Failed;
        if (it->workspaceKind != WorkspaceKind::Scratch && !neverStarted)
            return FakeReply::error(error_code::Conflict, "only scratch agents, or agents that never started, can be discarded");
        // Core keeps a discarded agent on the list as done; only sessions.remove takes it off.
        Session discarded = *it;
        discarded.state = SessionState::Done;
        discarded.endedAt = QDateTime::currentDateTimeUtc();
        pushSession(discarded);
        return FakeReply::ok();
    });
    s.setHandler("sessions.remove", [this](const QJsonObject &p) {
        if (!removeMethod) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        const auto ids = p.value("ids").toArray();
        if (ids.isEmpty()) return FakeReply::error(error_code::InvalidParams, "ids must name at least one agent");
        QJsonArray removed, kept;
        auto keep = [&](const QString &id, const QString &reason) { kept.append(QJsonObject{{"id", id}, {"reason", reason}}); };
        for (const auto &v : ids) {
            const QString id = v.toString();
            const auto it = sessions.find(id);
            if (it == sessions.end()) { keep(id, "there is no such agent (it may already be removed)"); continue; }
            if (it->state != SessionState::Done && it->state != SessionState::Failed) { keep(id, "it has not finished yet: finish or discard it first"); continue; }
            if (liveAgentIds.contains(id)) { keep(id, "its agent process is still running; nothing was stopped"); continue; }
            sessions.erase(it);
            removed.append(id);
            bool inboxChanged = false;
            for (auto &item : inbox) if (item.sessionId == id) { item.sessionId = QString(); inboxChanged = true; }
            m_server.pushEvent({{"type", "session_removed"}, {"data", QJsonObject{{"id", id}}}});
            if (inboxChanged) m_server.pushEvent({{"type", "inbox_changed"}, {"data", QJsonObject{}}});
        }
        return FakeReply::ok(QJsonObject{{"removed", removed}, {"kept", kept}});
    });
    s.setHandler("sessions.link_source", [this](const QJsonObject &p) {
        return withSession(p, [this, p](Session &x) {
            const QString item = p.value("source_item_id").toString();
            if (!inbox.contains(item)) return notFound("inbox item");
            x.sourceItemId = item;
            inbox[item].sessionId = x.id;
            pushSession(x);
            return sessionReply(x);
        });
    });
    auto markdown = [this](QMap<QString, QString> FakeDaemon::*field) {
        return [this, field](const QJsonObject &p) {
            const QString id = p.value("id").toString();
            if (!sessions.contains(id)) return notFound("agent");
            const QString text = (this->*field).value(id);
            return FakeReply::ok(QJsonObject{{"markdown", text.isNull() ? QJsonValue(QJsonValue::Null) : QJsonValue(text)}});
        };
    };
    s.setHandler("sessions.brief", markdown(&FakeDaemon::briefs));
    s.setHandler("sessions.diff", [this](const QJsonObject &p) {
        const QString id = p.value("id").toString();
        if (!sessions.contains(id)) return notFound("agent");
        return FakeReply::ok(QJsonObject{{"base", sessions[id].baseBranch.isEmpty() ? "main" : sessions[id].baseBranch}, {"patch", diffs.value(id)}});
    });
    s.setHandler("sessions.workers", [this](const QJsonObject &p) {
        if (!workersMethod) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        const QString id = p.value("id").toString();
        if (!sessions.contains(id)) return notFound("agent");
        QJsonArray out;
        if (workersSupported) out = workers.contains(id) ? workers.value(id) : QJsonArray{demoMain(sessions.value(id))};
        return FakeReply::ok(QJsonObject{{"supported", workersSupported}, {"workers", out}});
    });
    s.setHandler("sessions.worker", [this](const QJsonObject &p) {
        if (!workersMethod) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        const QString worker = p.value("worker").toString();
        const auto now = QDateTime::currentDateTimeUtc();
        QJsonArray steps;
        const QStringList texts{"Read the task and the design", "Searched for the files to change", "Read AgentPage.qml", "Edited the layout",
                                "Ran the tests: 2 failed", "Fixed the failing tests", "Ran the tests again"};
        for (int i = 0; i < texts.size(); ++i)
            steps << QJsonObject{{"at", formatTime(now.addSecs(-20 * (texts.size() - i)))}, {"text", texts[i]}};
        if (workerSteps > 0) {
            steps = {};
            for (int i = 1; i <= workerSteps; ++i) steps << QJsonObject{{"at", "2026-12-23T10:00:00Z"}, {"text", QString("Step %1").arg(i)}};
        }
        return FakeReply::ok(QJsonObject{{"task", workerTask(worker)}, {"steps", steps}});
    });
    s.setHandler("sessions.rules", [this](const QJsonObject &) { return FakeReply::ok(toArray(rules)); });

    // ---- inbox ----
    s.setHandler("inbox.list", [this](const QJsonObject &p) {
        QJsonArray out;
        for (const auto &i : inbox) {
            if (!p.value("include_dismissed").toBool() && i.dismissed) continue;
            SourceItem slim = i;
            QJsonObject detail;
            for (const char *key : {"type_label", "chips", "digest"})
                if (openMethod && i.detail.contains(QLatin1String(key))) detail.insert(QLatin1String(key), i.detail.value(QLatin1String(key)));
            slim.detail = detail;
            out.append(slim.toJson());
        }
        return FakeReply::ok(out);
    });
    s.setHandler("inbox.refresh", [this](const QJsonObject &) { return FakeReply::ok(QJsonObject{{"errors", QJsonArray::fromStringList(inboxRefreshErrors)}}); });
    auto itemMutator = [this](bool seen, bool dismissed) {
        return [this, seen, dismissed](const QJsonObject &p) {
            const QString id = p.value("id").toString();
            if (!inbox.contains(id)) return notFound("inbox item");
            if (seen) inbox[id].seen = true;
            if (dismissed) inbox[id].dismissed = true;
            SourceItem answer = inbox[id];
            if (!openMethod) answer.detail = {};
            return FakeReply::ok(answer.toJson());
        };
    };
    s.setHandler("inbox.mark_seen", itemMutator(true, false));
    s.setHandler("inbox.open", [this](const QJsonObject &p) {
        if (!openMethod) return FakeReply::error(error_code::MethodNotFound, "method not found");
        const QString id = p.value("id").toString();
        if (!inbox.contains(id)) return notFound("inbox item");
        ++opens;
        inbox[id].seen = true;
        inbox[id].changes.clear();
        QJsonObject answer = inbox[id].toJson();
        if (!detailError.isEmpty()) answer.insert("detail_error", detailError);
        return FakeReply::ok(answer);
    });
    s.setHandler("inbox.act", [this](const QJsonObject &p) {
        acts << p;
        const QString id = p.value("id").toString();
        if (!inbox.contains(id)) return notFound("inbox item");
        if (actDeferred) return FakeReply::defer();
        if (actFailure) return FakeReply::error(actFailure->first, actFailure->second);
        if (p.value("asks").toBool()) {
            if (checks.value(id).contains("asked_at")) return FakeReply::error(error_code::Conflict, "Already asked.");
            checks[id].insert("asked_at", "2026-12-23T09:00:00Z");
            m_server.pushEvent({{"type", "ticket_check_changed"}, {"data", checks.value(id)}});
        }
        if (p.value("action") == "status") {
            for (const auto &a : inbox[id].detail.value("actions").toArray())
                for (const auto &o : a.toObject().value("options").toArray())
                    if (a.toObject().value("id") == "status" && o.toObject().value("value") == p.value("value"))
                        inbox[id].status = o.toObject().value("label").toString();
            QJsonArray chips = inbox[id].detail.value("chips").toArray();
            if (!chips.isEmpty()) chips[0] = QJsonObject{{"text", inbox[id].status}, {"tone", "info"}};
            inbox[id].detail.insert("chips", chips);
        }
        m_server.pushEvent({{"type", "inbox_changed"}, {"data", QJsonObject{}}});
        QJsonObject answer = inbox[id].toJson();
        if (!actDetailError.isEmpty()) {
            answer.insert("detail_error", actDetailError);
            answer.remove("detail");
        }
        return FakeReply::ok(answer);
    });
    s.setHandler("inbox.people", [this](const QJsonObject &p) {
        peopleQueries << p;
        if (!peopleFailure.isEmpty()) return FakeReply::error(error_code::ConnectorUnreachable, peopleFailure);
        QJsonArray out;
        for (const char *name : {"Dana Levi", "Noam Bar", "Maya Cohen"})
            if (QString::fromLatin1(name).contains(p.value("query").toString(), Qt::CaseInsensitive))
                out << QJsonObject{{"id", QString::fromLatin1(name).section(' ', 0, 0).toLower()}, {"name", name}};
        return FakeReply::ok(out);
    });
    s.setHandler("inbox.draft_comment", [this](const QJsonObject &) {
        if (!draftFailure.isEmpty()) return FakeReply::error(-32012, draftFailure);
        return FakeReply::ok(QJsonObject{{"text", draftedComment}});
    });
    auto older = [] { return FakeReply::error(error_code::MethodNotFound, "method not found"); };
    auto allTemplates = [this] {
        QJsonArray out;
        for (const auto &t : std::as_const(templates)) out << t;
        return FakeReply::ok(out);
    };
    auto templatesChanged = [this] { m_server.pushEvent({{"type", "templates_changed"}, {"data", QJsonObject{}}}); };
    s.setHandler("templates.list", [=, this](const QJsonObject &) { return templatesMethod ? allTemplates() : older(); });
    s.setHandler("templates.save", [=, this](const QJsonObject &p) {
        if (!templatesMethod) return older();
        QJsonObject t = p.value("template").toObject();
        templateSaves << t;
        if (t.value("name").toString().trimmed().isEmpty()) return FakeReply::error(error_code::InvalidParams, "a template needs a name");
        if (t.value("id").toString().isEmpty()) t.insert("id", QString("t%1").arg(++m_nextId));
        auto found = std::find_if(templates.begin(), templates.end(), [&](const QJsonObject &o) { return o.value("id") == t.value("id"); });
        if (found != templates.end()) *found = t;
        else templates << t;
        templatesChanged();
        return FakeReply::ok(t);
    });
    s.setHandler("templates.delete", [=, this](const QJsonObject &p) {
        templates.removeIf([&](const QJsonObject &o) { return o.value("id") == p.value("id"); });
        templatesChanged();
        return FakeReply::ok();
    });
    s.setHandler("templates.sort", [=, this](const QJsonObject &p) {
        QList<QJsonObject> sorted;
        for (const auto &id : p.value("ids").toArray())
            for (const auto &t : std::as_const(templates))
                if (t.value("id") == id) sorted << t;
        for (const auto &t : std::as_const(templates))
            if (!sorted.contains(t)) sorted << t;
        templates = sorted;
        templatesChanged();
        return allTemplates();
    });
    s.setHandler("templates.from_session", [this](const QJsonObject &p) {
        return withSession(p, [](Session &x) {
            return FakeReply::ok(QJsonObject{{"id", ""}, {"name", x.name}, {"color", "grey"}, {"agent", toWire(x.agent)},
                                             {"workspace", "worktree"}, {"repo_path", x.repoPath}, {"first_prompt", "Look into the image."}});
        });
    });
    s.setHandler("inbox.digest", [this](const QJsonObject &p) {
        const QString id = p.value("id").toString();
        if (!inbox.contains(id)) return notFound("inbox item");
        if (inbox[id].source != SourceKind::Slack) return FakeReply::error(error_code::InvalidParams, "not a Slack item");
        QJsonObject detail = inbox[id].detail;
        detail.insert("digest", QJsonObject{{"state", "working"}});
        inbox[id].detail = detail;
        return FakeReply::ok(inbox[id].toJson());
    });
    s.setHandler("inbox.dismiss", itemMutator(true, true));
    s.setHandler("inbox.dismiss_many", [this](const QJsonObject &p) {
        lastDismissMany.clear();
        for (const auto &v : p.value("ids").toArray()) lastDismissMany << v.toString();
        int dismissed = 0;
        for (const QString &id : std::as_const(lastDismissMany)) {
            if (!inbox.contains(id) || inbox[id].dismissed) continue;
            inbox[id].seen = inbox[id].dismissed = true;
            ++dismissed;
        }
        if (dismissed > 0) m_server.pushEvent({{"type", "inbox_changed"}, {"data", QJsonObject{}}});
        return FakeReply::ok(QJsonObject{{"dismissed", dismissed}});
    });

    // ---- configuration ----
    // ---- updates ----
    auto unsupported = [this](const std::function<FakeReply(const QJsonObject &)> &then) {
        return [this, then](const QJsonObject &p) {
            if (!updatesMethods) return FakeReply::error(error_code::MethodNotFound, "unknown method");
            return then(p);
        };
    };
    s.setHandler("updates.status", unsupported([this](const QJsonObject &) { return FakeReply::ok(update.toJson()); }));
    s.setHandler("updates.check", unsupported([this](const QJsonObject &) {
        update.lastChecked = QDateTime::currentDateTimeUtc();
        return FakeReply::ok(update.toJson());
    }));
    s.setHandler("updates.install", unsupported([this](const QJsonObject &p) {
        const QString version = p.value("version").toString();
        lastInstallParams = p;
        if (!installRefusal.isEmpty()) return FakeReply::error(error_code::Conflict, installRefusal);
        if (capabilities.contains("direct_terminal") && !p.value("stop_agents").toBool())
            for (const auto &x : sessions) if (x.state == SessionState::Running) return FakeReply::error(error_code::Conflict, "agents are running; stop them first");
        if (!update.blocker.isEmpty()) return FakeReply::error(error_code::Conflict, update.blocker);
        if (!update.available || update.available->version != version || update.phase == UpdatePhase::Downloading || update.phase == UpdatePhase::Installing)
            return FakeReply::error(error_code::Conflict, "that version is not on offer, or an install is already running");
        lastInstallVersion = version;
        update.phase = UpdatePhase::Downloading;
        update.progress = 0;
        update.error.clear();
        QTimer::singleShot(updateStepMs, this, [this] { stepInstall(25); });
        return FakeReply::ok(update.toJson());
    }));
    s.setHandler("settings.get", [this](const QJsonObject &) { return FakeReply::ok(settings.toJson()); });
    s.setHandler("settings.save", [this](const QJsonObject &p) {
        const auto incoming = p.value("settings").toObject();
        for (const char *key : {"claude_path", "codex_path"}) {
            const QString path = incoming.value(key).toString();
            if (path.isEmpty() || path == settings.toJson().value(key).toString()) continue; // only a new value is checked
            if (!path.startsWith('/') && !path.startsWith("~/"))
                return FakeReply::error(error_code::InvalidParams, QString("%1 must be a full path to an executable file, such as /usr/local/bin/%2").arg(key, QString(key).section('_', 0, 0)));
            if (brokenPrograms.contains(path))
                return FakeReply::error(error_code::InvalidParams, QString("%1 is not an executable file").arg(path));
        }
        // What is not sent stays as it is stored; a Core without connectors.connect stores the object whole (0.1.2 did).
        QJsonObject merged = connectMethod ? settings.toJson() : QJsonObject();
        for (auto it = incoming.begin(); it != incoming.end(); ++it) merged.insert(it.key(), it.value());
        const auto before = settings;
        settings = Settings::fromJson(merged);
        if ((settings.jiraBaseUrl != before.jiraBaseUrl || settings.jiraEmail != before.jiraEmail) && connectors.value("jira").value("is_set").toBool())
            setConnector("jira", "unchecked");
        return FakeReply::ok(settings.toJson());
    });
    s.setHandler("agents.programs", [this](const QJsonObject &) {
        if (!programsMethod) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        QJsonArray out;
        const QJsonObject current = settings.toJson();
        const QStringList agents = capabilities.contains("agent_opencode") ? QStringList{"claude", "codex", "opencode"} : QStringList{"claude", "codex"};
        for (const QString &agent : agents) {
            QString set = current.value(agent + "_path").toString();
            if (set.startsWith("~/")) set = "/home/sam/" + set.mid(2);
            QJsonObject o{{"agent", agent}};
            if (!set.isEmpty()) {
                o["source"] = "setting";
                const bool broken = brokenPrograms.contains(set);
                o["path"] = broken ? QJsonValue() : QJsonValue(set);
                o["problem"] = broken ? QJsonValue(QString("The path of %1 in Settings: %2 does not exist").arg(agent, set)) : QJsonValue();
            } else if (missingPrograms.contains(agent)) {
                o["source"] = "missing";
                o["path"] = QJsonValue();
                o["problem"] = QString("%1 was not found").arg(agent);
            } else {
                o["source"] = "found";
                o["path"] = agent == "claude" ? "/home/sam/.local/bin/claude" : agent == "codex" ? "/usr/local/bin/codex" : "/home/sam/.opencode/bin/opencode";
                o["problem"] = QJsonValue();
            }
            out.append(o);
        }
        return FakeReply::ok(out);
    });
    s.setHandler("credentials.list", [this](const QJsonObject &) { return FakeReply::ok(toArray(credentials)); });
    s.setHandler("credentials.save", [this](const QJsonObject &p) {
        lastCredentialSave = p;
        const auto b = CredentialBinding::fromJson(p.value("binding").toObject());
        if (!b) return FakeReply::error(error_code::InvalidParams, "bad binding");
        credentials.insert(b->name, *b);
        return FakeReply::ok(b->toJson());
    });
    s.setHandler("credentials.delete", [this](const QJsonObject &p) {
        credentials.remove(p.value("name").toString()); return FakeReply::ok();
    });
    s.setHandler("hosts.list", [this](const QJsonObject &) { return FakeReply::ok(toArray(hosts)); });
    s.setHandler("hosts.add", [this](const QJsonObject &p) {
        Host h = hosts.value(p.value("name").toString());
        if (h.name.isEmpty()) {
            h.name = p.value("name").toString();
            h.sshTarget = p.value("ssh_target").toString();
            h.status = HostStatus::Connecting;
        }
        for (auto [key, path] : {std::pair{"claude_path", &h.claudePath}, {"codex_path", &h.codexPath}, {"opencode_path", &h.opencodePath}})
            if (p.contains(key)) *path = p.value(key).toString();
        hosts.insert(h.name, h);
        return FakeReply::ok(h.toJson());
    });
    s.setHandler("hosts.remove", [this](const QJsonObject &p) {
        hosts.remove(p.value("name").toString()); return FakeReply::ok();
    });
    s.setHandler("repos.list", [this](const QJsonObject &) { return FakeReply::ok(toArray(repos)); });
    s.setHandler("repos.save", [this](const QJsonObject &p) {
        const auto r = RepoConfig::fromJson(p.value("repo").toObject());
        if (!r) return FakeReply::error(error_code::InvalidParams, "bad repo");
        repos.insert(r->path, *r);
        return FakeReply::ok(r->toJson());
    });
    s.setHandler("notes.list", [this](const QJsonObject &p) {
        QJsonArray out;
        for (const auto &n : notes) if (n.sessionId == p.value("session_id").toString()) out.append(n.toJson());
        return FakeReply::ok(out);
    });
    s.setHandler("notes.export", [this](const QJsonObject &p) {
        for (auto &n : notes) if (n.sessionId == p.value("session_id").toString()) n.exported = true;
        return FakeReply::ok(QJsonObject{{"path", "/home/me/Second Brain/Switchyard Logs/export.md"}});
    });
    s.setHandler("usage.summary", [this](const QJsonObject &) {
        TokenUsage total;
        QJsonObject by;
        for (const auto &x : sessions) {
            total.inputTokens += x.usage.inputTokens;
            total.outputTokens += x.usage.outputTokens;
            total.estimatedCostUsd += x.usage.estimatedCostUsd;
            by.insert(x.id, x.usage.toJson());
        }
        return FakeReply::ok(QJsonObject{{"total", total.toJson()}, {"by_session", by}, {"unpriced_models", QJsonArray::fromStringList(unpricedModels)}});
    });
    // ---- usage history, machine load, the AI tools' files ----
    s.setHandler("usage.history", [this](const QJsonObject &p) {
        if (!usageHistoryMethod) return FakeReply::error(error_code::MethodNotFound, "method not found");
        ++usageCalls;
        const int days = p.value("days").toInt();
        if (days < 1 || days > 366) return FakeReply::error(error_code::InvalidParams, "days must be 1 to 366");
        return FakeReply::ok(usageHistory(days).toJson());
    });
    s.setHandler("machine.status", [this](const QJsonObject &p) {
        if (!machineMethod) return FakeReply::error(error_code::MethodNotFound, "method not found");
        ++machineCalls;
        lastMachinePeriod = p.value("period").toString();
        if (lastMachinePeriod != "hour" && lastMachinePeriod != "day") return FakeReply::error(error_code::InvalidParams, "period must be hour or day");
        return FakeReply::ok(machineStatus(lastMachinePeriod).toJson());
    });
    s.setHandler("extensions.warnings", [this](const QJsonObject &) {
        if (!extensionWarningsMethod) return FakeReply::error(error_code::MethodNotFound, "method not found");
        return FakeReply::ok(QJsonArray::fromStringList(warnings));
    });
    s.setHandler("tool_files.list", [this](const QJsonObject &) {
        if (!toolFilesMethod) return FakeReply::error(error_code::MethodNotFound, "method not found");
        QJsonArray out;
        for (const auto &f : toolFiles) out.append(f.file.toJson());
        return FakeReply::ok(out);
    });
    s.setHandler("tool_files.read", [this](const QJsonObject &p) {
        if (!toolFilesMethod) return FakeReply::error(error_code::MethodNotFound, "method not found");
        const auto it = toolFiles.constFind(p.value("id").toString());
        if (it == toolFiles.cend()) return FakeReply::error(error_code::NotFound, "no such file");
        if (!it->file.problem.isEmpty()) return FakeReply::error(error_code::InvalidParams, it->file.problem);
        return FakeReply::ok(ToolFileContent{it->file, it->content, it->file.exists ? QStringLiteral("r%1").arg(it->revision) : QString()}.toJson());
    });
    s.setHandler("tool_files.save", [this](const QJsonObject &p) {
        if (!toolFilesMethod) return FakeReply::error(error_code::MethodNotFound, "method not found");
        const auto it = toolFiles.find(p.value("id").toString());
        if (it == toolFiles.end()) return FakeReply::error(error_code::NotFound, "no such file");
        if (!toolSaveRefusal.isEmpty()) return FakeReply::error(error_code::InvalidParams, toolSaveRefusal);
        const QString expected = it->file.exists ? QStringLiteral("r%1").arg(it->revision) : QString();
        if (p.value("revision").toString() != expected) return FakeReply::error(error_code::Conflict, "The file changed after it was read");
        const QString content = p.value("content").toString();
        if (it->file.kind == ToolFileKind::Settings && it->file.name.endsWith(".json") && QJsonDocument::fromJson(content.toUtf8()).isNull())
            return FakeReply::error(error_code::InvalidParams, it->file.name + ": this is not valid JSON, nothing was written");
        it->content = content;
        it->file.exists = true;
        it->file.size = quint64(content.toUtf8().size());
        it->file.modifiedAt = QDateTime::currentDateTimeUtc();
        ++it->revision;
        return FakeReply::ok(ToolFileContent{it->file, it->content, QStringLiteral("r%1").arg(it->revision)}.toJson());
    });
    auto missing = [](const QString &method) { return FakeReply::error(error_code::MethodNotFound, "method not found: " + method); };
    s.setHandler("connectors.list", [this, missing](const QJsonObject &) {
        if (!connectorsMethod) return missing("connectors.list");
        QJsonArray out;
        for (const auto &e : std::as_const(connectors))
            out.append(connectMethod ? e : QJsonObject{{"name", e.value("name")}, {"is_set", e.value("is_set")}});
        return FakeReply::ok(out);
    });
    s.setHandler("connectors.set_token", [this, missing](const QJsonObject &p) {
        if (!connectorsMethod) return missing("connectors.set_token");
        const QString name = p.value("name").toString();
        if (!connectors.contains(name)) return FakeReply::error(error_code::InvalidParams, "unknown connector");
        receivedTokens.insert(name, p.value("token").toString());
        setConnector(name, "unchecked");
        return FakeReply::ok();
    });
    auto turn = [this](const QString &name, bool on) {
        const auto kind = fromWire<SourceKind>(name);
        if (!kind) return;
        settings.enabledSources.removeAll(*kind);
        if (on) settings.enabledSources << *kind;
    };
    m_connect = [this, missing, turn](const QJsonObject &p) {
        if (!connectorsMethod || !connectMethod) return missing("connectors.connect");
        const QString name = p.value("name").toString(), token = p.value("token").toString(), site = p.value("site").toString();
        if (!connectors.contains(name)) return FakeReply::error(error_code::NotFound, "no such connector");
        // There is no token for AWS: the profiles are asked.
        if (name == "aws") {
            awsConnects << p;
            if (p.contains("token")) return FakeReply::error(error_code::InvalidParams, "AWS takes no token");
            if (!awsRefusal.first.isEmpty()) {
                FakeReply r = FakeReply::error(error_code::ConnectorRefused, awsRefusal.first);
                QJsonObject data{{"reason", awsRefusal.first}};
                if (!awsRefusal.second.isEmpty()) data.insert("command", awsRefusal.second);
                r.errorData = data;
                return r;
            }
            const QJsonObject entry = connectorEntry(name, "connected");
            turn(name, true);
            setConnector(entry);
            return FakeReply::ok(entry);
        }
        const bool unchecked = p.value("unchecked").toBool();
        const QString title = name == "jira" ? "Jira" : name == "github" ? "GitHub" : name == "slack" ? "Slack"
            : name.startsWith("yumdrake") ? "Yumdrake" : "1Password";
        auto refused = [](const QString &field, const QString &why) {
            FakeReply r = FakeReply::error(error_code::ConnectorRefused, why);
            r.errorData = QJsonObject{{"field", field}, {"reason", why}};
            return r;
        };
        if (token.isEmpty() && !connectors.value(name).value("is_set").toBool()) return refused("token", "Enter a token.");
        if (token.isEmpty() && tokenSites.contains(name) && tokenSites.value(name) != site)
            return refused("token", "Enter this token again for the new server.");
        if (!unchecked) {
            if (site.contains("nosuch")) return refused("site", "There is no Jira site at " + site + ".");
            if (token.contains("bad"))
                return refused("token", name == "jira" ? "Jira did not accept this email and token. A token made \"with scopes\" does not work here."
                    : name == "slack" && token.startsWith("xoxb") ? "This is a bot token. Copy the User OAuth Token."
                    : title + " did not accept this token.");
            if (name == "yumdrake_agents" && token == receivedTokens.value("yumdrake"))
                return refused("token", "Agents need a token of their own.");
            if (token.contains("offline") || site.contains("offline"))
                return FakeReply::error(error_code::ConnectorUnreachable, title + " cannot be reached: the connection timed out.");
        }
        if (!token.isEmpty()) receivedTokens.insert(name, token);
        QJsonObject entry = connectorEntry(name, unchecked ? "unchecked" : token.contains("limited") ? "incomplete" : "connected");
        if (name == "jira" && !site.isEmpty()) {
            settings.jiraBaseUrl = "https://" + site;
            settings.jiraEmail = p.value("email").toString();
            if (entry.contains("place")) entry["place"] = site;
        }
        if (name.startsWith("yumdrake")) {
            settings.yumdrakeUrl = site;
            tokenSites.insert(name, site);
            if (entry.contains("access") && name == "yumdrake_agents" && token.contains("write")) entry["access"] = "changes";
        }
        turn(name, true);
        setConnector(entry);
        return FakeReply::ok(entry);
    };
    reinstallConnect();
    s.setHandler("aws.profiles", [this](const QJsonObject &) {
        if (!capabilities.contains("aws_inbox")) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        return FakeReply::ok(awsProfiles());
    });
    s.setHandler("connectors.check", [this, missing](const QJsonObject &p) {
        if (!connectorsMethod || !connectMethod) return missing("connectors.check");
        const QString name = p.value("name").toString(), state = connectors.value(name).value("state").toString();
        if (!connectors.contains(name)) return FakeReply::error(error_code::NotFound, "no such connector");
        if (state != "refused" && state != "incomplete") setConnector(name, connectors.value(name).value("is_set").toBool() ? "connected" : "not_set");
        return FakeReply::ok(connectors.value(name));
    });
    s.setHandler("connectors.disconnect", [this, missing, turn](const QJsonObject &p) {
        if (!connectorsMethod || !connectMethod) return missing("connectors.disconnect");
        const QString name = p.value("name").toString();
        if (!connectors.contains(name)) return FakeReply::error(error_code::NotFound, "no such connector");
        turn(name, false);
        setConnector(name, "not_set");
        return FakeReply::ok(connectors.value(name));
    });
    s.setHandler("connectors.test_query", [this, missing](const QJsonObject &p) {
        if (!connectorsMethod || !connectMethod) return missing("connectors.test_query");
        const QString jql = p.value("jql").toString();
        if (jql.contains("===")) {
            const QString why = "Error in the JQL query: expecting an operator but got '='.";
            FakeReply r = FakeReply::error(error_code::ConnectorRefused, why);
            r.errorData = QJsonObject{{"field", "jql"}, {"reason", why}};
            return r;
        }
        if (jql.contains("offline")) return FakeReply::error(error_code::ConnectorUnreachable, "Jira cannot be reached.");
        return FakeReply::ok(QJsonObject{{"count", 23}});
    });
    // ---- skills and plugins ----
    auto findExt = [this](const QString &id) -> QJsonObject * {
        for (auto &e : extensions) if (e.value("id").toString() == id) return &e;
        return nullptr;
    };
    auto changed = [this] { m_server.pushEvent({{"type", "extensions_changed"}, {"data", QJsonObject()}}); };
    s.setHandler("extensions.list", [this](const QJsonObject &p) {
        QJsonArray out;
        QString agent = p.value("agent").toString();
        const QString sid = p.value("session_id").toString();
        if (!sid.isEmpty()) {
            if (!sessions.contains(sid)) return FakeReply::error(error_code::NotFound, "no such agent");
            agent = toWire(sessions.value(sid).agent);
        }
        for (const auto &e : extensions) {
            if (!agent.isEmpty() && e.value("agent").toString() != agent) continue;
            if (!sid.isEmpty() && !e.value("enabled").toBool()) continue; // an agent only sees what is on
            out.append(e);
        }
        return FakeReply::ok(out);
    });
    s.setHandler("extensions.get", [this, findExt](const QJsonObject &p) {
        const QString id = p.value("id").toString();
        const auto *e = findExt(id);
        if (!e) return FakeReply::error(error_code::NotFound, "no such skill or plugin");
        QJsonArray skills;
        for (const auto &x : extensions) if (x.value("plugin_id").toString() == id) skills.append(x);
        QJsonArray files;
        for (const auto &f : extensionFiles.value(id)) files.append(f);
        return FakeReply::ok(QJsonObject{{"extension", *e}, {"markdown", extensionMarkdown.value(id)}, {"files", files}, {"skills", skills}});
    });
    s.setHandler("extensions.set_enabled", [this, findExt, changed](const QJsonObject &p) {
        auto *e = findExt(p.value("id").toString());
        if (!e) return FakeReply::error(error_code::NotFound, "no such skill or plugin");
        if (!e->value("can_toggle").toBool()) return FakeReply::error(error_code::Conflict, "this cannot be switched on or off");
        (*e)["enabled"] = p.value("enabled").toBool();
        changed();
        return FakeReply::ok(*e);
    });
    s.setHandler("extensions.available", [this](const QJsonObject &p) {
        QJsonArray out;
        const QString agent = p.value("agent").toString(), query = p.value("query").toString();
        for (const auto &a : availablePlugins) {
            if (!agent.isEmpty() && a.value("agent").toString() != agent) continue;
            if (!query.isEmpty() && !a.value("name").toString().contains(query, Qt::CaseInsensitive)
                && !a.value("description").toString().contains(query, Qt::CaseInsensitive)) continue;
            out.append(a);
        }
        return FakeReply::ok(out);
    });
    s.setHandler("extensions.install", [this, changed](const QJsonObject &p) {
        const QString name = p.value("name").toString(), market = p.value("marketplace").toString(), agent = p.value("agent").toString();
        for (auto &a : availablePlugins) {
            if (a.value("name").toString() != name || a.value("marketplace").toString() != market || a.value("agent").toString() != agent) continue;
            if (a.value("installed").toBool()) return FakeReply::error(error_code::Conflict, "already installed");
            a["installed"] = true;
            QJsonObject e{{"id", agent + ":plugin:" + name}, {"kind", "plugin"}, {"agent", agent}, {"scope", "user"}, {"name", name},
                          {"description", a.value("description")}, {"version", a.value("version")}, {"source", market},
                          {"path", "/home/sam/." + agent + "/plugins/" + name}, {"enabled", true}, {"can_toggle", true},
                          {"can_remove", true}, {"runs_code", a.value("runs_code").isArray() ? a.value("runs_code") : QJsonValue(QJsonArray())}};
            extensions.append(e);
            extensionMarkdown.insert(e.value("id").toString(), "# " + name + "\n\n" + a.value("description").toString());
            changed();
            return FakeReply::ok(e);
        }
        return FakeReply::error(error_code::NotFound, "no such plugin in that marketplace");
    });
    s.setHandler("extensions.update", [this, findExt, changed](const QJsonObject &p) {
        auto *e = findExt(p.value("id").toString());
        if (!e) return FakeReply::error(error_code::NotFound, "no such skill or plugin");
        (*e)["version"] = "9.9.9";
        changed();
        return FakeReply::ok(*e);
    });
    s.setHandler("extensions.remove", [this, findExt, changed](const QJsonObject &p) {
        const QString id = p.value("id").toString();
        auto *e = findExt(id);
        if (!e) return FakeReply::error(error_code::NotFound, "no such skill or plugin");
        if (!e->value("can_remove").toBool()) return FakeReply::error(error_code::Conflict, "this cannot be removed");
        const QString name = e->value("name").toString();
        extensions.removeIf([&](const QJsonObject &x) { return x.value("id").toString() == id || x.value("plugin_id").toString() == id; });
        for (auto &a : availablePlugins) if (a.value("name").toString() == name) a["installed"] = false;
        changed();
        return FakeReply::ok();
    });
    s.setHandler("marketplaces.list", [this](const QJsonObject &) { QJsonArray a; for (const auto &m : marketplaces) a.append(m); return FakeReply::ok(a); });
    s.setHandler("marketplaces.add", [this, changed](const QJsonObject &p) {
        const QString source = p.value("source").toString();
        if (source.trimmed().isEmpty()) return FakeReply::error(error_code::InvalidParams, "source is empty");
        QJsonObject m{{"agent", p.value("agent")}, {"name", source.section('/', -1)}, {"source", source}};
        marketplaces.append(m);
        changed();
        return FakeReply::ok(m);
    });
    s.setHandler("marketplaces.remove", [this, changed](const QJsonObject &p) {
        const int before = marketplaces.size();
        marketplaces.removeIf([&](const QJsonObject &m) { return m.value("name") == p.value("name") && m.value("agent") == p.value("agent"); });
        if (marketplaces.size() == before) return FakeReply::error(error_code::NotFound, "no such marketplace");
        changed();
        return FakeReply::ok();
    });
}

void FakeDaemon::changeToolFileOnDisk(const QString &id, const QString &content)
{
    auto it = toolFiles.find(id);
    if (it == toolFiles.end()) return;
    it->content = content;
    it->file.exists = true;
    ++it->revision;
}

namespace {
/// Deterministic pseudo-random numbers in [0,1): the sample curves look alive and are the same on every run.
struct Noise {
    quint64 state = 7;
    Noise() = default;
    explicit Noise(const QString &seed) : state(7) { for (const QChar ch : seed) state = state * 31 + ch.unicode(); }
    double next() { state = state * 6364136223846793005ULL + 1442695040888963407ULL; return double(state >> 40) / double(1 << 24); }
};
}

UsageHistory FakeDaemon::usageHistory(int days) const
{
    UsageHistory h;
    const QDate today = QDate::currentDate();
    h.to = today;
    h.from = today.addDays(-(days - 1));
    h.timesSince = usageTimesSince;
    QSet<QString> seen;
    for (const auto &e : usageEntries)
        if (e.day >= h.from && e.day <= h.to) { h.entries << e; seen.insert(e.sessionId); }
    for (const auto &s : usageSessions)
        if (seen.contains(s.id)) h.sessions << s;
    return h;
}

MachineStatus FakeDaemon::machineStatus(const QString &period) const
{
    MachineStatus m;
    m.cores = 12;
    m.memoryTotalBytes = 36ull * 1000 * 1000 * 1000;
    m.diskFreeBytes = 212ull * 1000 * 1000 * 1000;
    m.intervalSeconds = 10;
    if (machineEmpty) return m;
    const bool hour = period == "hour";
    const int count = hour ? 360 : 1440, stepSeconds = hour ? 10 : 60;
    const QDateTime now = QDateTime::currentDateTimeUtc();
    struct Who { QString id; double cpu, memoryGb, disk, network; bool hasNetwork; };
    QList<Who> who;
    for (const auto &x : sessions) {
        if (x.workspaceKind == WorkspaceKind::Scratch && x.state != SessionState::Running) continue;
        if (x.state == SessionState::Running) who << Who{x.id, x.id == "s3" ? 27.0 : 6.0, x.id == "s3" ? 6.8 : 1.8, x.id == "s3" ? 14e6 : 3e6, x.id == "s3" ? 1.2e6 : 0.4e6, x.id != "s4"};
        else if (x.state == SessionState::WaitingOnMe) who << Who{x.id, 1.0, 2.0, 0.0, 0.0, false};
    }
    QMap<QString, Noise> noise;
    for (const auto &w : who) noise.insert(w.id, Noise(w.id));
    Noise rest("rest");
    double memoryDrift = 0;
    for (int i = 0; i < count; ++i) {
        MachinePoint p;
        p.at = now.addSecs(-qint64(count - 1 - i) * stepSeconds);
        double cpuSum = 0, memSum = 0, diskSum = 0, netSum = 0;
        memoryDrift += (rest.next() - 0.45) * 0.04;
        for (const auto &w : who) {
            auto &n = noise[w.id];
            const double level = 0.8 + 0.3 * std::sin(i / (count / 14.0) + w.cpu) + 0.12 * (n.next() - 0.5); // slow swells, a little jitter
            const bool burst = n.next() > 0.985;
            Load l;
            l.cpuPercent = qMin(100.0, w.cpu * level * (burst ? 1.8 : 1.0));
            l.memoryBytes = quint64((w.memoryGb * (0.9 + 0.1 * level)) * 1e9);
            l.diskBytesPerSecond = w.disk * level * (burst ? 2.0 : 1.0);
            if (w.hasNetwork) l.networkBytesPerSecond = w.network * level;
            cpuSum += *l.cpuPercent;
            memSum += double(*l.memoryBytes);
            diskSum += *l.diskBytesPerSecond;
            netSum += l.networkBytesPerSecond.value_or(0);
            p.sessions.insert(w.id, l);
        }
        p.total.cpuPercent = qMin(100.0, cpuSum + 13 * (0.7 + rest.next() * 0.6));
        p.total.memoryBytes = quint64(memSum + (11.5 + memoryDrift) * 1e9);
        p.total.diskBytesPerSecond = diskSum + 4e6 * (0.5 + rest.next());
        p.total.networkBytesPerSecond = netSum + 0.8e6 * (0.5 + rest.next());
        m.history << p;
    }
    for (const auto &w : who) {
        MachineSession ms;
        ms.sessionId = w.id;
        if (w.cpu > 5) {
            ms.processes << ProcessGroup{"cargo", 2, w.cpu * 0.62, quint64(w.memoryGb * 0.35e9)}
                         << ProcessGroup{"rustc", 1, w.cpu * 0.22, quint64(w.memoryGb * 0.3e9)}
                         << ProcessGroup{"claude", 1, w.cpu * 0.11, quint64(w.memoryGb * 0.25e9)}
                         << ProcessGroup{"git", 1, w.cpu * 0.03, quint64(w.memoryGb * 0.02e9)};
            ms.processCount = 5;
        } else {
            ms.processes << ProcessGroup{"claude", 1, w.cpu, quint64(w.memoryGb * 0.8e9)};
            ms.processCount = 3;
        }
        if (w.id != "s2") ms.folderBytes = quint64((1.4 + (w.id.back().unicode() % 5) * 0.7) * 1e9);
        m.sessions << ms;
    }
    if (docker) {
        auto d = *docker;
        for (auto &c : d.containers) {
            if (!c.cpuHistory.isEmpty() || !c.load.cpuPercent) continue;
            Noise n(c.name);
            const qint64 running = c.startedAt.isValid() ? c.startedAt.secsTo(now) / stepSeconds : count; // no line from before it started
            for (int i = 0; i < count; ++i) {
                const double wave = 0.7 + 0.55 * std::sin(i * 0.13 + double(c.name.size())) * std::sin(i * 0.041) + 0.1 * n.next();
                c.cpuHistory << (count - i > running ? std::nullopt : std::optional<double>(i == count - 1 ? *c.load.cpuPercent : qMax(0.0, *c.load.cpuPercent * wave)));
            }
        }
        m.docker = d;
    }
    MachineDay d;
    d.since = now.addSecs(-6 * 3600);
    d.busiestAt = now.addSecs(-3 * 3600);
    d.busiestCpuPercent = 88;
    d.peakMemoryBytes = quint64(29.6e9);
    d.agentsWrittenBytes = quint64(61e9);
    m.today = d;
    return m;
}

QString FakeDaemon::workerTask(const QString &worker) const
{
    return QString("Task of %1: change what the design asks for, keep the tests passing and report what was not verified.").arg(worker);
}

void FakeDaemon::seedDemo()

{
    const auto now = QDateTime::currentDateTimeUtc();
    auto make = [&](const QString &id, const QString &name, SessionState st, AgentKind agent, WorkspaceKind kind,
                    const QString &branch, int minutesAgo) {
        Session x;
        x.id = id;
        x.name = name;
        x.state = st;
        x.agent = agent;
        x.host = "local";
        x.workspaceKind = kind;
        x.branch = branch;
        x.repoPath = kind == WorkspaceKind::Worktree ? "/home/sam/IdeaProjects/infra" : QString();
        x.baseBranch = kind == WorkspaceKind::Worktree ? "main" : QString();
        x.path = kind == WorkspaceKind::Scratch ? "/home/sam/switchyard/scratch/" + id : "/home/sam/IdeaProjects/infra-wt/" + id;
        x.createdAt = now.addSecs(-60 * minutesAgo);
        x.usage = {12000, 3400, 80000, 9000, 0.42};
        sessions.insert(id, x);
        return x;
    };
    SourceItem jira;
    jira.id = "i1"; jira.source = SourceKind::Jira; jira.externalId = "DO-4631"; jira.url = "https://example.atlassian.net/browse/DO-4631";
    jira.title = "Move dev Mongo to DocumentDB"; jira.body = "Dev Mongo runs on a single EC2 instance. Move it to **DocumentDB** in the dev account.\n\n- terraform module\n- connection string in Secrets Manager";
    jira.status = "In Progress"; jira.changes = {"Comment from Dana", "Priority raised"}; jira.updatedAt = now.addSecs(-300);
    SourceItem pr; pr.id = "i2"; pr.source = SourceKind::Github; pr.externalId = "infra#812"; pr.url = "https://github.com/example/infra/pull/812";
    pr.title = "Review: add EKS node group autoscaling"; pr.body = "The node group of the dev cluster now scales between **2 and 6** nodes."; pr.status = "Review requested"; pr.updatedAt = now.addSecs(-900);
    SourceItem slack; slack.id = "i3"; slack.source = SourceKind::Slack; slack.externalId = "C01/1712"; slack.url = "https://example.slack.com/archives/C01/p1712";
    slack.title = "Find why the Jenkins agent image is flaky and fix it";
    slack.body = "## What is asked\n\nFind why the Jenkins agent image fails about one build in five, and fix it before Thursday."; slack.status = "reacted"; slack.seen = true; slack.updatedAt = now.addSecs(-5000);
    jira.detail = sampleDetail("i1"); pr.detail = sampleDetail("i2"); slack.detail = sampleDetail("i3");
    for (const auto &i : {jira, pr, slack}) inbox.insert(i.id, i);

    auto a = make("s1", "DO-4631 DocDB migration", SessionState::WaitingOnMe, AgentKind::Claude, WorkspaceKind::Worktree, "DO-4631-dev-mongo-to-docdb", 20);
    a.waitingReason = WaitingReason::Question; a.sourceItemId = "i1"; a.prUrl = ""; sessions[a.id] = a; inbox["i1"].sessionId = "s1";
    auto b = make("s2", "Tune ALB health checks", SessionState::WaitingOnMe, AgentKind::Codex, WorkspaceKind::Worktree, "scratch/2026-05-01-1", 12);
    b.waitingReason = WaitingReason::Terminal; sessions[b.id] = b;
    make("s3", "Jenkins agent image", SessionState::Running, AgentKind::Claude, WorkspaceKind::Worktree, "fix/agent-image", 45);
    make("s4", "Scratch: parse CloudTrail", SessionState::Running, AgentKind::Claude, WorkspaceKind::Scratch, "", 8);
    auto c = make("s5", "EKS autoscaling review", SessionState::Review, AgentKind::Claude, WorkspaceKind::Worktree, "feat/eks-autoscaling", 200);
    c.prUrl = "https://github.com/example/infra/pull/812"; sessions[c.id] = c;
    make("s6", "Rotate Packer base AMI", SessionState::Done, AgentKind::Codex, WorkspaceKind::Worktree, "chore/ami", 900);
    make("s7", "Terraform state move", SessionState::Failed, AgentKind::Claude, WorkspaceKind::Worktree, "fix/state-move", 100);
    sessions["s7"].failureReason = "git worktree add failed: fatal: 'fix/state-move' is already checked out at '/home/sam/IdeaProjects/infra'. "
                                   "Remove the other worktree or pick another branch name, then retry.";
    // Answers of workspace.suggest: found with two other repositories, found by link, not sure, a problem.
    auto repo = [](const QString &name) { return QJsonObject{{"path", "/home/sam/IdeaProjects/" + name}, {"name", name}}; };
    noSuggestion = {{"primary", QJsonValue::Null}, {"also", QJsonArray()}, {"confidence", "none"}, {"reason", ""}, {"method", "none"}, {"problem", QJsonValue::Null}};
    suggestions["i1"] = {{"primary", repo("infra")}, {"also", QJsonArray{repo("terraform-modules"), repo("ci-tools")}}, {"confidence", "high"},
                         {"reason", "The ticket moves a database that infra's Terraform creates; the modules and the CI image may change too."},
                         {"method", "agent"}, {"problem", QJsonValue::Null}};
    suggestions["i2"] = {{"primary", repo("infra")}, {"also", QJsonArray()}, {"confidence", "high"}, {"reason", "The pull request belongs to example/infra."},
                         {"method", "link"}, {"problem", QJsonValue::Null}};
    suggestions["i3"] = {{"primary", repo("ci-tools")}, {"also", QJsonArray{repo("infra")}}, {"confidence", "low"}, {"reason", "Jenkins is mentioned."},
                         {"method", "agent"}, {"problem", QJsonValue::Null}};
    // The workers diagram: 5 workers (s3), 40 (s1), 1000 (s5); the others have the agent alone.
    for (const auto &[id, count] : {std::pair<QString, int>{"s3", 5}, {"s1", 40}, {"s5", 1000}}) workers[id] = demoWorkers(sessions.value(id), count);
    suggestions["jenkins"] = {{"primary", repo("ci-tools")}, {"also", QJsonArray{repo("infra")}}, {"confidence", "medium"}, {"reason", "The text is about the Jenkins agent image."},
                              {"method", "agent"}, {"problem", QJsonValue::Null}};

    briefs["s1"] = "# DO-4631: Move dev Mongo to DocumentDB\n\nSource: https://example.atlassian.net/browse/DO-4631\n\n- Terraform module for the cluster\n- Connection string in Secrets Manager\n";
    diffs["s3"] = "diff --git a/images/agent/Dockerfile b/images/agent/Dockerfile\n--- a/images/agent/Dockerfile\n+++ b/images/agent/Dockerfile\n@@ -1,3 +1,4 @@\n-FROM jenkins/inbound-agent:3206.vb_15dcf73f6a_9-3\n+FROM jenkins/inbound-agent:3283.v92c105e0f819-1\n RUN apt-get update\n+COPY certs/ /usr/local/share/ca-certificates/\n";
    rules = {{RuleScope::Global, "/home/sam/.claude/CLAUDE.md", AgentKind::Claude, "# Global rules\n- Conventional commits\n"},
             {RuleScope::Repo, "/home/sam/IdeaProjects/infra/CLAUDE.md", AgentKind::Claude, "# infra\n- terraform fmt before commit\n"},
             {RuleScope::Global, "/home/sam/.codex/AGENTS.md", AgentKind::Codex, "# Global rules (Codex)\n"}};
    Note n; n.id = "n1"; n.sessionId = "s1"; n.kind = NoteKind::Plan; n.body = "# Plan\n\n1. Add `modules/docdb` with a 2-node cluster\n2. Wire the dev environment to it\n3. Write the connection string to Secrets Manager\n4. Open a draft PR\n"; n.createdAt = now.addSecs(-600);
    notes << n;

    // ---- usage history: three months of sample entries, a few unknowns on purpose ----
    usageTimesSince = now.addDays(-20);
    {
        struct S { QString id, name; AgentKind agent; QString repo; std::optional<SessionState> state; int start, length; double cost, hoursWorked; std::optional<double> hoursWaited; QString model; bool pr; };
        const QList<S> list = {
            {"s1", "DO-4631 DocDB migration", AgentKind::Claude, "infra", SessionState::WaitingOnMe, 6, 7, 31.63, 16, 4.0, "claude-opus-5-5", false},
            {"s2", "Tune ALB health checks", AgentKind::Codex, "infra", SessionState::WaitingOnMe, 8, 9, 14.20, 13, 9.6, "gpt-5-codex", false},
            {"s3", "Jenkins agent image", AgentKind::Claude, "infra", SessionState::Running, 3, 4, 16.75, 8, 0.8, "claude-sonnet-5-5", false},
            {"s4", "Scratch: parse CloudTrail", AgentKind::Claude, QString(), SessionState::Running, 1, 2, 1.06, 2.4, 0.6, "claude-haiku-5-5", false},
            {"s5", "EKS autoscaling review", AgentKind::Claude, "infra", SessionState::Review, 12, 6, 24.84, 11, 11.2, "claude-opus-5-5", true},
            {"s6", "Rotate Packer base AMI", AgentKind::Codex, "infra", SessionState::Done, 20, 8, 21.02, 19, 2.8, "gpt-5-codex", true},
            {"s7", "Terraform state move", AgentKind::Claude, "ci-tools", SessionState::Failed, 26, 5, 7.50, 5.6, 2.0, "claude-sonnet-5-5", false},
            {"s8", "Move CI cache to S3", AgentKind::Codex, "ci-tools", SessionState::Done, 58, 14, 28.40, 22, std::nullopt, "gpt-5-codex", true},
            // The month before the last one, so that a comparison with it reads like real life (a little less than now).
            {"s10", "Rework the runner image", AgentKind::Claude, "ci-tools", SessionState::Done, 36, 10, 44.00, 21, 6.0, "claude-opus-5-5", true},
            {"s11", "Tidy the Terraform variables", AgentKind::Claude, "infra", SessionState::Done, 52, 9, 28.00, 14, 3.5, "claude-sonnet-5-5", true},
            {"s9", "Split the network module", AgentKind::Claude, "infra", std::nullopt, 80, 17, 41.10, 27, std::nullopt, "", false}};
        for (const auto &x : list) {
            UsageSession us;
            us.id = x.id; us.name = x.name; us.agent = x.agent; us.repo = x.repo; us.state = x.state;
            us.createdAt = now.addDays(-x.start);
            us.workedSeconds = quint64(x.hoursWorked * 3600);
            if (x.hoursWaited) us.waitedSeconds = quint64(*x.hoursWaited * 3600);
            us.pullRequest = x.pr;
            usageSessions << us;
            Noise noise(x.id);
            QList<double> weights;
            double total = 0;
            for (int i = 0; i < x.length; ++i) { weights << 0.4 + noise.next(); total += weights.last(); }
            for (int i = 0; i < x.length; ++i) {
                const int back = x.start - i;
                if (back < 0) break;
                UsageEntry e;
                e.day = QDate::currentDate().addDays(-back);
                e.sessionId = x.id;
                e.model = x.model;
                e.usage.estimatedCostUsd = x.cost * weights[i] / total;
                e.usage.inputTokens = quint64(e.usage.estimatedCostUsd * 160000);
                e.usage.outputTokens = quint64(e.usage.estimatedCostUsd * 30000);
                // What is read from the cache is most of what a model reads; Claude also writes to it.
                e.usage.cacheReadTokens = e.usage.inputTokens * (x.model.contains("opus") ? 10 : x.model.contains("sonnet") ? 7 : 4);
                e.usage.cacheWriteTokens = x.agent == AgentKind::Claude ? e.usage.inputTokens * 9 / 10 : 0;
                usageEntries << e;
            }
        }
    }
    warnings = {};

    // ---- Docker: containers of three agents and two that belong to none ----
    {
        DockerStatus d;
        d.state = DockerState::Running;
        d.name = "Docker Desktop"; d.version = "29.1";
        d.imagesBytes = 24'600'000'000ull; d.volumesBytes = 8'100'000'000ull;
        auto add = [&](const QString &id, const QString &name, const QString &image, const QString &project, const QString &service, const QString &session,
                       ContainerRelation relation, ContainerHealth health, double cpu, double memoryGb, std::optional<double> limitGb, double diskKb, double networkKb,
                       const QStringList &ports, const QString &folder, const QStringList &mounts, const QStringList &volumes, int minutes, int restarts) {
            MachineContainer c;
            c.id = id; c.name = name; c.image = image; c.project = project; c.service = service; c.sessionId = session; c.relation = relation; c.health = health;
            c.load.cpuPercent = cpu; c.load.memoryBytes = quint64(memoryGb * 1e9); c.load.diskBytesPerSecond = diskKb * 1e3; c.load.networkBytesPerSecond = networkKb * 1e3;
            if (limitGb) c.memoryLimitBytes = quint64(*limitGb * 1.073741824e9);
            c.ports = ports; c.folder = folder; c.mounts = mounts; c.volumes = volumes;
            c.startedAt = now.addSecs(-60 * minutes); c.restarts = quint32(restarts);
            d.containers << c;
        };
        const QString retry = "/home/sam/switchyard/worktrees/infra/jenkins-agent-image";
        add("3f9c1a7be204", "retry-postgres-1", "postgres:18-alpine", "retry", "postgres", "s3", ContainerRelation::OwnFolder, ContainerHealth::Healthy, 4.2, 0.65, 2, 3100, 200, {"5433 -> 5432"}, retry, {}, {"retry_pgdata"}, 42, 0);
        add("a81d55e0c9f2", "retry-api-1", "retry-api:dev", "retry", "api", "s3", ContainerRelation::OwnFolder, ContainerHealth::Unhealthy, 3.1, 0.41, 1, 200, 400, {"8081 -> 8080"}, retry, {"./services/api -> /app"}, {}, 41, 3);
        add("77b0de91f3aa", "retry-valkey-1", "valkey/valkey:9-alpine", "retry", "valkey", "s3", ContainerRelation::OwnFolder, ContainerHealth::Healthy, 0.4, 0.05, 1, 0, 100, {"6380 -> 6379"}, retry, {}, {}, 42, 0);
        add("c2e4471d08b6", "docdb-mongo-1", "mongo:8.2", "docdb", "mongo", "s1", ContainerRelation::OwnFolder, ContainerHealth::Healthy, 1.3, 1.5, 4, 600, 0, {"27018 -> 27017"}, "/home/sam/switchyard/worktrees/infra/mongo-to-documentdb", {}, {"docdb_data"}, 380, 0);
        add("e90a3bc6157d", "docdb-localstack-1", "localstack/localstack:4", "docdb", "localstack", "s1", ContainerRelation::OwnFolder, ContainerHealth::None, 0.8, 0.8, std::nullopt, 100, 0, {"4566 -> 4566"}, "/home/sam/switchyard/worktrees/infra/mongo-to-documentdb", {"./localstack -> /etc/localstack"}, {}, 380, 0);
        add("51f7c08e2b9d", "ci-tools-jenkins-1", "jenkins/jenkins:2.541-lts", "ci-tools", "jenkins", "s2", ContainerRelation::Repository, ContainerHealth::Healthy, 2.2, 2.0, 4, 400, 0, {"8090 -> 8080", "50000 -> 50000"}, "/home/sam/IdeaProjects/infra", {"./casc -> /var/jenkins_home/casc"}, {"jenkins_home"}, 1560, 0);
        add("08d2ba6e94c1", "monitoring-grafana-1", "grafana/grafana:12.3.1", "monitoring", "grafana", "", ContainerRelation::None, ContainerHealth::Healthy, 0.5, 0.23, std::nullopt, 0, 0, {"3000 -> 3000"}, "/home/sam/homelab/monitoring", {}, {"grafana_data"}, 5760, 0);
        add("bd6613f0a75e", "monitoring-prometheus-1", "prom/prometheus:v3.8.0", "monitoring", "prometheus", "", ContainerRelation::None, ContainerHealth::None, 1.1, 0.5, std::nullopt, 800, 100, {"9090 -> 9090"}, "/home/sam/homelab/monitoring", {"./prometheus.yml -> /etc/prometheus/prometheus.yml"}, {"prometheus_data"}, 5760, 0);
        docker = d;
    }
    settings.remoteControl = true; // a Core that has the setting

    // ---- the AI tools' own files ----
    {
        auto file = [&](const QString &id, AgentKind agent, ToolFileKind kind, const QString &name, const QString &path, bool exists, const QString &content) {
            ToolFile f;
            f.id = id; f.agent = agent; f.kind = kind; f.name = name; f.path = path; f.exists = exists;
            f.size = quint64(content.toUtf8().size());
            if (exists) f.modifiedAt = now.addDays(-2);
            toolFiles.insert(id, ToolFileData{f, content, 1});
        };
        file("claude/CLAUDE.md", AgentKind::Claude, ToolFileKind::Instructions, "CLAUDE.md", "~/.claude/CLAUDE.md", true,
             "# Rules for every project\n\n## Working with me\n- Be brief. Say what you ran.\n- When a choice is not obvious, say why in a sentence.\n\n## Code\n- Write a failing test before a fix.\n- Follow the names already used in the file.\n- No new dependency without asking.\n\n## Git\n- Conventional commits: feat, fix, chore, docs.\n- Never push to main.\n");
        file("codex/AGENTS.md", AgentKind::Codex, ToolFileKind::Instructions, "AGENTS.md", "~/.codex/AGENTS.md", false, QString());
        file("claude/agents/reviewer.md", AgentKind::Claude, ToolFileKind::Agent, "reviewer", "~/.claude/agents/reviewer.md", true,
             "---\nname: reviewer\ndescription: Reads a diff and reports real problems.\ntools: Read, Grep, Glob\n---\n\nReport only problems that would change the result.\n");
        file("claude/agents/test-writer.md", AgentKind::Claude, ToolFileKind::Agent, "test-writer", "~/.claude/agents/test-writer.md", true,
             "---\nname: test-writer\ndescription: Writes a focused failing test.\n---\n\nCover one behaviour per test.\n");
        file("claude/commands/ship.md", AgentKind::Claude, ToolFileKind::Command, "ship", "~/.claude/commands/ship.md", true, "Commit, push and open a pull request.\n");
        file("claude/settings.json", AgentKind::Claude, ToolFileKind::Settings, "settings.json", "~/.claude/settings.json", true,
             "{\n  \"model\": \"opus\",\n  \"permissions\": {\n    \"allow\": [\"Bash(git status)\", \"Bash(cargo test:*)\"],\n    \"deny\": [\"Read(./.env)\"]\n  }\n}\n");
        file("codex/config.toml", AgentKind::Codex, ToolFileKind::Settings, "config.toml", "~/.codex/config.toml", true,
             "model = \"gpt-5-codex\"\n");
        ToolFile broken;
        broken.id = "claude/agents/broken.md"; broken.agent = AgentKind::Claude; broken.kind = ToolFileKind::Agent; broken.name = "broken";
        broken.path = "~/.claude/agents/broken.md"; broken.exists = true; broken.problem = "This file is not text (it is not valid UTF-8), so it cannot be shown or saved here.";
        toolFiles.insert(broken.id, ToolFileData{broken, QString(), 1});
    }

    RepoConfig r; r.path = "/home/sam/IdeaProjects/infra"; r.defaultBaseBranch = "main"; r.worktreeRoot = "/home/sam/IdeaProjects/infra-wt";
    repos.insert(r.path, r);
    Host h; h.name = "debian-box"; h.sshTarget = "sam@debian-box.lan"; h.status = HostStatus::Connected; h.daemonVersion = "0.1.0";
    hosts.insert(h.name, h);
    CredentialBinding cb; cb.name = "aws-agent-readonly"; cb.kind = "aws_role"; cb.reference = "arn:aws:iam::123456789012:role/agent-readonly";
    cb.awsSourceProfile = "admin"; cb.awsRegion = "eu-west-1";
    credentials.insert(cb.name, cb);
    settings.enabledSources = {SourceKind::Jira, SourceKind::Github};
    settings.jiraBaseUrl = "https://example.atlassian.net";
    settings.jiraEmail = "sam@example.com";
    for (const auto &[name, state] : {std::pair{"jira", "connected"}, {"github", "connected"}, {"slack", "not_set"}, {"onepassword", "connected"}})
        connectors.insert(name, connectorEntry(name, state));
    auto ext = [&](const QString &id, const QString &kind, const QString &agent, const QString &scope, const QString &name, const QString &desc,
                   const QString &version, const QString &source, bool enabled, bool toggle, bool remove, const QString &plugin, const QStringList &runs) {
        QJsonObject e{{"id", id}, {"kind", kind}, {"agent", agent}, {"scope", scope}, {"name", name}, {"description", desc},
                      {"path", "/home/sam/." + agent + "/" + name}, {"enabled", enabled}, {"can_toggle", toggle}, {"can_remove", remove}};
        if (!version.isEmpty()) e["version"] = version;
        if (!source.isEmpty()) e["source"] = source;
        if (!plugin.isEmpty()) e["plugin_id"] = plugin;
        e["runs_code"] = QJsonArray::fromStringList(runs);
        extensions.append(e);
    };
    ext("claude:plugin:superpowers", "plugin", "claude", "user", "superpowers", "Planning, TDD and review workflows", "5.0.7", "superpowers-marketplace", true, true, true, "", {"hooks"});
    ext("claude:plugin:terraform-helper", "plugin", "claude", "user", "terraform-helper", "Terraform review helpers", "1.2.0", "infra-marketplace", false, true, true, "", {"hooks", "mcp_servers"});
    ext("claude:skill:brainstorming", "skill", "claude", "plugin", "brainstorming", "Explore intent and design before building", "5.0.7", "superpowers-marketplace", true, false, false, "claude:plugin:superpowers", {});
    ext("claude:skill:writing-plans", "skill", "claude", "plugin", "writing-plans", "Turn a spec into an implementation plan", "5.0.7", "superpowers-marketplace", true, false, false, "claude:plugin:superpowers", {});
    ext("claude:skill:release-notes", "skill", "claude", "user", "release-notes", "Draft release notes from merged PRs", "", "", true, true, true, "", {});
    ext("claude:skill:repo-conventions", "skill", "claude", "project", "repo-conventions", "This repository's commit and branch rules", "", "", true, true, false, "", {});
    ext("codex:skill:code-review", "skill", "codex", "builtin", "code-review", "Review a diff for correctness", "", "", true, false, false, "", {});
    ext("codex:plugin:aws-tools", "plugin", "codex", "user", "aws-tools", "AWS CLI helpers", "0.4.1", "codex-community", true, true, true, "", {"mcp_servers"});
    extensionMarkdown["claude:plugin:superpowers"] = "# Superpowers\n\nA library of workflows.\n\n![tracker](https://tracker.example.com/pixel.png)\n\nSee [the docs](https://example.com/docs).\n\n<script>alert(1)</script>\n\n- brainstorming\n- writing-plans\n";
    extensionFiles["claude:plugin:superpowers"] = {"README.md", "hooks/session-start.sh", "skills/brainstorming/SKILL.md", "skills/writing-plans/SKILL.md"};
    extensionMarkdown["claude:skill:brainstorming"] = "# Brainstorming\n\nUse before any creative work.\n\n**Always** ask one question at a time.\n";
    extensionFiles["claude:skill:brainstorming"] = {"SKILL.md"};
    extensionMarkdown["claude:plugin:terraform-helper"] = "# Terraform helper\n\nAdds plan review hooks and an MCP server.\n";
    extensionFiles["claude:plugin:terraform-helper"] = {"README.md", "hooks/pre-plan.sh", ".mcp.json"};
    availablePlugins.append({{"agent", "claude"}, {"name", "sql-tools"}, {"marketplace", "infra-marketplace"}, {"description", "SQL review and migration helpers"}, {"version", "0.9.0"}, {"installed", false}, {"runs_code", QJsonArray{"mcp_servers"}}});
    availablePlugins.append({{"agent", "claude"}, {"name", "terraform-helper"}, {"marketplace", "infra-marketplace"}, {"description", "Terraform review helpers"}, {"version", "1.2.0"}, {"installed", true}});
    availablePlugins.append({{"agent", "codex"}, {"name", "k8s-tools"}, {"marketplace", "codex-community"}, {"description", "kubectl helpers"}, {"version", "0.2.0"}, {"installed", false}, {"runs_code", QJsonValue(QJsonValue::Null)}});
    marketplaces.append({{"agent", "claude"}, {"name", "superpowers-marketplace"}, {"source", "obra/superpowers-marketplace"}});
    marketplaces.append({{"agent", "claude"}, {"name", "infra-marketplace"}, {"source", "example/infra-marketplace"}});
    marketplaces.append({{"agent", "codex"}, {"name", "codex-community"}, {"source", "example/codex-community"}});
}
