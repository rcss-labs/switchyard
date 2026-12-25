// A plan as it looks on a working day: eight agents, one with 11 steps in 3 goals, one asking, one failed, two finished,
// a goal that two agents share and one that nobody works on.
#pragma once

#include <QJsonArray>
#include <QJsonObject>

#include "testing/fakedaemon.h"

inline void seedBusyPlan(FakeDaemon &d)
{
    using namespace sy;
    const QDateTime now = QDateTime::currentDateTimeUtc();
    const auto ago = [&](int minutes) { return now.addSecs(-60 * minutes).toString(Qt::ISODate); };
    d.sessions.clear();
    const auto agent = [&](const char *id, const QString &name, SessionState state, AgentKind kind, const char *repo) {
        Session s;
        s.id = id;
        s.name = name;
        s.state = state;
        s.agent = kind;
        s.host = "local";
        s.workspaceKind = WorkspaceKind::Worktree;
        s.repoPath = QString("/home/sam/code/") + repo;
        s.path = s.repoPath + "-wt/" + id;
        s.branch = QString("feat/") + id;
        s.createdAt = now.addSecs(-3 * 3600);
        s.lastEventAt = now.addSecs(-600);
        d.sessions.insert(s.id, s);
    };
    agent("yum", "Yumdrake in Switchyard", SessionState::Running, AgentKind::Claude, "switchyard");
    agent("helper", "Codex helper that writes the release notes of the next version", SessionState::WaitingOnMe, AgentKind::Codex, "switchyard");
    agent("timeline", "Timeline fix: events of one day are drawn over each other", SessionState::Running, AgentKind::Claude, "switchyard");
    agent("docdb", "Move dev Mongo to DocumentDB", SessionState::Done, AgentKind::Claude, "infra");
    agent("ami", "Rotate the Packer base AMI in all three regions", SessionState::Done, AgentKind::Codex, "infra");
    agent("jenkins", "Jenkins agent image fails one build in five", SessionState::Failed, AgentKind::Claude, "infra");
    agent("eks", "EKS node group autoscaling", SessionState::Running, AgentKind::Claude, "infra");
    agent("state", "Terraform state move", SessionState::Running, AgentKind::Claude, "infra");
    d.sessions["yum"].progress = RunProgress{};
    d.sessions["yum"].progress->workingSince = now.addSecs(-2 * 3600 - 60);
    d.sessions["helper"].waitingReason = WaitingReason::Question;
    Question q;
    q.id = "q1";
    q.kind = "choice";
    q.title = "Should the notes name the redesign?";
    q.askedAt = now.addSecs(-240);
    d.sessions["helper"].question = q;
    d.sessions["jenkins"].failureReason = "The agent's terminal ended with status 1.";

    const auto step = [&](const char *id, const QString &title, const char *state, const char *session, int minutes = 0, QJsonObject more = {}) {
        more.insert("id", id);
        more.insert("title", title);
        more.insert("state", state);
        more.insert("source", "stated");
        if (*session) more.insert("session_id", session);
        if (minutes) more.insert("since", ago(minutes));
        return more;
    };
    const auto goal = [](const char *id, const QString &title, const QStringList &sessions, const QJsonArray &steps) {
        int done = 0;
        for (const auto &s : steps) done += s.toObject().value("state").toString() == "done";
        return QJsonObject{{"id", id}, {"title", title}, {"source", "stated"}, {"session_ids", QJsonArray::fromStringList(sessions)},
                           {"done", done}, {"total", int(steps.size())}, {"steps", steps}};
    };
    const QJsonArray release{
        goal("api", "Deploy runs in Core", {"yum"}, {
            step("types", "Shared types of the runs", "done", "yum", 180),
            step("client", "Client for the Yumdrake API", "done", "yum", 150),
            step("login", "Sign-in of the agents", "done", "yum", 130),
            step("relay", "Relay to hosts", "done", "yum", 95)}),
        goal("apps", "The screens of the three apps", {"yum"}, {
            step("kde", "KDE settings and the runs screen", "done", "yum", 70),
            step("gnome", "GNOME settings and the runs screen", "done", "yum", 55),
            step("mac", "macOS settings", "done", "yum", 40),
            step("review", "Final review of everything, on all three desktops and against a real Yumdrake", "running", "yum", 12, {{"by", "Core reviewer"}})}),
        goal("ship", "Release 0.1.20", {"yum"}, {
            step("notes", "What is new in 0.1.20", "todo", "yum"),
            step("merge", "Merge", "todo", "yum"),
            step("tag", "Release 0.1.20", "todo", "yum")}),
        goal("notes", "Release notes", {"helper"}, {
            step("draft", "Draft from the merged pull requests", "done", "helper", 30),
            step("ask", "Choose what to say about the redesign", "waiting", "helper", 4, {{"waiting_for", "you"}, {"note", "Two wordings are ready."}}),
            step("final", "Publish with the release", "todo", "helper")}),
        goal("timeline", "Timeline that can be read", {"timeline"}, {
            step("repro", "Show the overlap in a test", "done", "timeline", 60),
            step("rows", "One row for each event", "done", "timeline", 35),
            step("dark", "Colours in the dark theme", "running", "timeline", 9),
            step("narrow", "Narrow window", "todo", "timeline"),
            step("pics", "Pictures for you", "todo", "timeline")})};
    const QJsonArray infra{
        goal("docdb", "DocumentDB in dev", {"docdb"}, {step("module", "Terraform module", "done", "docdb", 500), step("move", "Move the data", "done", "docdb", 400)}),
        goal("ami", "New base AMI", {"ami"}, {step("bake", "Bake", "done", "ami", 900), step("roll", "Roll out", "done", "ami", 800)}),
        goal("image", "Stable Jenkins agent image", {"jenkins"}, {
            step("find", "Find why it fails", "done", "jenkins", 90),
            step("fix", "Pin the plugin versions", "failed", "jenkins", 20, {{"note", "The build of the image fails: plugin checksum does not match."}}),
            step("roll", "Roll out the image", "todo", "jenkins")}),
        goal("cluster", "Dev cluster scales by itself", {"eks", "state"}, {
            step("asg", "Autoscaling policy", "running", "eks", 25),
            step("move", "Move the state of the node group", "running", "state", 14),
            step("plan", "Plan in TerraDuckTel", "todo", "eks"),
            step("both", "Check both clusters", "todo", "")})};
    const QJsonArray later{goal("later", "Clean up old scratch agents", {}, {step("list", "List them", "todo", "")})};
    const auto group = [](const char *id, const QString &title, const QJsonArray &goals) {
        return QJsonObject{{"id", id}, {"title", title}, {"source", "stated"}, {"goals", goals}};
    };
    d.plan = QJsonObject{
        {"groups", QJsonArray{group("release", "Version 0.1.20", release), group("infra", "Infrastructure", infra), group("later", "Later", later)}},
        {"counts", QJsonObject{{"done", 15}, {"running", 4}, {"waiting", 1}, {"failed", 1}, {"todo", 10}, {"skipped", 0}}},
        {"seen_at", ago(120)},
        {"changes", QJsonArray{QJsonObject{{"at", ago(40)}, {"group", "release"}, {"goal", "apps"}, {"step", "mac"}, {"title", "macOS settings"}, {"from", "running"}, {"to", "done"}},
                               QJsonObject{{"at", ago(20)}, {"group", "infra"}, {"goal", "image"}, {"step", "fix"}, {"title", "Pin the plugin versions"}, {"from", "running"}, {"to", "failed"}}}},
        {"waits", QJsonArray{QJsonObject{{"kind", "question"}, {"session_id", "helper"}, {"question_id", "q1"}, {"title", "Codex helper that writes the release notes of the next version"},
                                         {"text", "Should the notes name the redesign, or only list what changed?"}, {"since", ago(4)}},
                             QJsonObject{{"kind", "step"}, {"session_id", "helper"}, {"goal", "notes"}, {"step", "ask"}, {"title", "Choose what to say about the redesign"}, {"text", "Two wordings are ready."}, {"since", ago(4)}}}},
        {"notes", QJsonArray{}}, {"taught_text", ""}};
    if (!d.capabilities.contains("plan")) d.capabilities << "plan";
}
