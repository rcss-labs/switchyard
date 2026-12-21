#include "fakedaemon.h"

#include <QJsonArray>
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

FakeDaemon::FakeDaemon(FakeServer &server, QObject *parent) : QObject(parent), m_server(server)
{
    PolicyProfile balanced;
    balanced.name = "balanced";
    for (auto cap : {Capability::WorkspaceFiles, Capability::LocalCommands, Capability::GitPushOwnBranch, Capability::OpenDraftPr,
                     Capability::AwsRead, Capability::TerraformPlan, Capability::UseCredentialHelpers, Capability::WriteBackComments})
        balanced.rules.insert(cap, {RuleMode::Allow, true});
    for (auto cap : {Capability::FilesOutsideWorkspace, Capability::MarkPrReady, Capability::AwsWriteNonprod,
                     Capability::NetworkOutsideAllowlist, Capability::InstallSystemPackages})
        balanced.rules.insert(cap, {RuleMode::Ask, true});
    for (auto cap : {Capability::PushProtectedOrMerge, Capability::AwsWriteProd, Capability::TerraformApply, Capability::ReadRawSecrets})
        balanced.rules.insert(cap, {RuleMode::Block, false});
    balanced.protectedBranches = {"main", "master"};
    balanced.networkAllowlist = {"github.com", "registry.terraform.io"};
    balanced.prodAwsProfiles = {"prod"};
    policies.insert(balanced.name, balanced);
    Host local;
    local.name = "local";
    local.status = HostStatus::Connected;
    hosts.insert(local.name, local);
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

void FakeDaemon::addApproval(const Approval &approval)
{
    approvals.insert(approval.id, approval);
    m_server.pushEvent({{"type", "approval_requested"}, {"data", approval.toJson()}});
    setState(approval.sessionId, SessionState::WaitingOnMe, WaitingReason::Approval);
}

FakeReply FakeDaemon::requireAdmin(const QJsonObject &params, const std::function<FakeReply()> &then)
{
    if (params.value("admin_token").toString() != QLatin1String(kAdminToken))
        return FakeReply::error(error_code::AdminRequired, "admin token required");
    return then();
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
    s.setHandler("system.ping", [](const QJsonObject &) { return FakeReply::ok(QJsonObject{{"version", "0.1.0-fake"}}); });
    s.setHandler("events.subscribe", [](const QJsonObject &) { return FakeReply::ok(); });
    s.setHandler("admin.unlock", [this](const QJsonObject &) {
        if (refuseAdminUnlock) return FakeReply::error(error_code::PolicyDenied, "unlock refused");
        return FakeReply::ok(QJsonObject{{"admin_token", kAdminToken},
                                         {"expires_at", formatTime(QDateTime::currentDateTimeUtc().addSecs(300))}});
    });

    // ---- agents ----
    s.setHandler("sessions.list", [this](const QJsonObject &) { return FakeReply::ok(toArray(sessions)); });
    s.setHandler("sessions.get", [this](const QJsonObject &p) { return withSession(p, sessionReply); });
    s.setHandler("sessions.create", [this](const QJsonObject &p) {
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
        n.policy = p.value("policy").toString("balanced");
        n.sourceItemId = p.value("source_item_id").toString();
        n.tmuxTarget = "switchyard:" + n.id;
        n.state = SessionState::Preparing;
        n.createdAt = QDateTime::currentDateTimeUtc();
        sessions.insert(n.id, n);
        if (inbox.contains(n.sourceItemId)) inbox[n.sourceItemId].sessionId = n.id;
        return sessionReply(n);
    });
    s.setHandler("sessions.attach_command", [this](const QJsonObject &p) {
        if (!sessions.contains(p.value("id").toString())) return notFound("agent");
        return FakeReply::ok(QJsonObject{{"argv", QJsonArray::fromStringList(attachArgv)}});
    });
    s.setHandler("sessions.approve_plan", [this](const QJsonObject &p) {
        return withSession(p, [this](Session &x) { x.state = SessionState::Running; x.waitingReason.reset(); pushSession(x); return sessionReply(x); });
    });
    s.setHandler("sessions.request_plan_changes", [this](const QJsonObject &p) {
        return withSession(p, [this](Session &x) { x.state = SessionState::Planning; x.waitingReason.reset(); pushSession(x); return sessionReply(x); });
    });
    s.setHandler("sessions.retry", [this](const QJsonObject &p) {
        return withSession(p, [this](Session &x) { x.state = SessionState::Running; pushSession(x); return sessionReply(x); });
    });
    s.setHandler("sessions.finish", [this](const QJsonObject &p) {
        return withSession(p, [this](Session &x) {
            x.state = x.workspaceKind == WorkspaceKind::Scratch ? SessionState::Done : SessionState::Review;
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
        if (it->workspaceKind != WorkspaceKind::Scratch) return FakeReply::error(error_code::Conflict, "only scratch agents can be discarded");
        sessions.erase(it);
        m_server.pushEvent({{"type", "session_removed"}, {"data", QJsonObject{{"id", id}}}});
        return FakeReply::ok();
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
    s.setHandler("sessions.set_overrides", [this](const QJsonObject &p) {
        return withSession(p, [this, p](Session &x) {
            x.overrides = overridesFromJson(p.value("overrides").toObject());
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
    s.setHandler("sessions.plan", markdown(&FakeDaemon::plans));
    s.setHandler("sessions.diff", [this](const QJsonObject &p) {
        const QString id = p.value("id").toString();
        if (!sessions.contains(id)) return notFound("agent");
        return FakeReply::ok(QJsonObject{{"base", sessions[id].baseBranch.isEmpty() ? "main" : sessions[id].baseBranch}, {"patch", diffs.value(id)}});
    });
    s.setHandler("sessions.rules", [this](const QJsonObject &) { return FakeReply::ok(toArray(rules)); });

    // ---- approvals ----
    s.setHandler("approvals.list", [this](const QJsonObject &p) {
        QJsonArray out;
        for (const auto &a : approvals) {
            if (p.contains("session_id") && !p.value("session_id").isNull() && a.sessionId != p.value("session_id").toString()) continue;
            if (p.value("pending_only").toBool() && !a.pending()) continue;
            out.append(a.toJson());
        }
        return FakeReply::ok(out);
    });
    s.setHandler("approvals.decide", [this](const QJsonObject &p) {
        const QString id = p.value("id").toString();
        if (!approvals.contains(id)) return notFound("approval");
        auto &a = approvals[id];
        if (!a.pending()) return FakeReply::error(error_code::Conflict, "approval already decided");
        const auto decision = fromWire<ApprovalDecision>(p.value("decision").toString());
        if (!decision) return FakeReply::error(error_code::InvalidParams, "bad decision");
        if (*decision == ApprovalDecision::Always && p.value("admin_token").toString() != QLatin1String(kAdminToken))
            return FakeReply::error(error_code::AdminRequired, "admin token required");
        a.decision = decision;
        a.answeredFrom = fromWire<AnsweredFrom>(p.value("answered_from").toString());
        a.note = p.value("note").toString();
        a.decidedAt = QDateTime::currentDateTimeUtc();
        m_server.pushEvent({{"type", "approval_decided"}, {"data", a.toJson()}});
        bool stillPending = false;
        for (const auto &o : approvals) stillPending |= o.pending() && o.sessionId == a.sessionId;
        if (!stillPending && sessions.contains(a.sessionId)) setState(a.sessionId, SessionState::Running);
        return FakeReply::ok(a.toJson());
    });

    // ---- inbox ----
    s.setHandler("inbox.list", [this](const QJsonObject &p) {
        QJsonArray out;
        for (const auto &i : inbox)
            if (p.value("include_dismissed").toBool() || !i.dismissed) out.append(i.toJson());
        return FakeReply::ok(out);
    });
    s.setHandler("inbox.refresh", [this](const QJsonObject &) { return FakeReply::ok(QJsonObject{{"errors", QJsonArray::fromStringList(inboxRefreshErrors)}}); });
    auto itemMutator = [this](bool seen, bool dismissed) {
        return [this, seen, dismissed](const QJsonObject &p) {
            const QString id = p.value("id").toString();
            if (!inbox.contains(id)) return notFound("inbox item");
            if (seen) inbox[id].seen = true;
            if (dismissed) inbox[id].dismissed = true;
            return FakeReply::ok(inbox[id].toJson());
        };
    };
    s.setHandler("inbox.mark_seen", itemMutator(true, false));
    s.setHandler("inbox.dismiss", itemMutator(true, true));

    // ---- configuration ----
    s.setHandler("policies.list", [this](const QJsonObject &) { return FakeReply::ok(toArray(policies)); });
    s.setHandler("policies.save", [this](const QJsonObject &p) {
        return requireAdmin(p, [this, p] {
            const auto profile = PolicyProfile::fromJson(p.value("profile").toObject());
            if (!profile) return FakeReply::error(error_code::InvalidParams, "bad profile");
            policies.insert(profile->name, *profile);
            return FakeReply::ok(profile->toJson());
        });
    });
    s.setHandler("policies.delete", [this](const QJsonObject &p) {
        return requireAdmin(p, [this, p] { policies.remove(p.value("name").toString()); return FakeReply::ok(); });
    });
    s.setHandler("settings.get", [this](const QJsonObject &) { return FakeReply::ok(settings.toJson()); });
    s.setHandler("settings.save", [this](const QJsonObject &p) {
        return requireAdmin(p, [this, p] { settings = Settings::fromJson(p.value("settings").toObject()); return FakeReply::ok(settings.toJson()); });
    });
    s.setHandler("credentials.list", [this](const QJsonObject &) { return FakeReply::ok(toArray(credentials)); });
    s.setHandler("credentials.save", [this](const QJsonObject &p) {
        return requireAdmin(p, [this, p] {
            const auto b = CredentialBinding::fromJson(p.value("binding").toObject());
            if (!b) return FakeReply::error(error_code::InvalidParams, "bad binding");
            credentials.insert(b->name, *b);
            return FakeReply::ok(b->toJson());
        });
    });
    s.setHandler("credentials.delete", [this](const QJsonObject &p) {
        return requireAdmin(p, [this, p] { credentials.remove(p.value("name").toString()); return FakeReply::ok(); });
    });
    s.setHandler("hosts.list", [this](const QJsonObject &) { return FakeReply::ok(toArray(hosts)); });
    s.setHandler("hosts.add", [this](const QJsonObject &p) {
        return requireAdmin(p, [this, p] {
            Host h;
            h.name = p.value("name").toString();
            h.sshTarget = p.value("ssh_target").toString();
            h.status = HostStatus::Connecting;
            hosts.insert(h.name, h);
            return FakeReply::ok(h.toJson());
        });
    });
    s.setHandler("hosts.remove", [this](const QJsonObject &p) {
        return requireAdmin(p, [this, p] { hosts.remove(p.value("name").toString()); return FakeReply::ok(); });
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
    s.setHandler("connectors.list", [this](const QJsonObject &) {
        QJsonArray out;
        for (auto it = connectors.cbegin(); it != connectors.cend(); ++it) out.append(QJsonObject{{"name", it.key()}, {"configured", it.value()}});
        return FakeReply::ok(out);
    });
    s.setHandler("connectors.set_token", [this](const QJsonObject &p) {
        return requireAdmin(p, [this, p] {
            const QString name = p.value("name").toString();
            if (!connectors.contains(name)) return FakeReply::error(error_code::InvalidParams, "unknown connector");
            receivedTokens.insert(name, p.value("token").toString());
            connectors[name] = true;
            return FakeReply::ok();
        });
    });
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
        x.repoPath = kind == WorkspaceKind::Worktree ? "/home/pavel/IdeaProjects/infra" : QString();
        x.baseBranch = kind == WorkspaceKind::Worktree ? "main" : QString();
        x.path = kind == WorkspaceKind::Scratch ? "/home/pavel/switchyard/scratch/" + id : "/home/pavel/IdeaProjects/infra-wt/" + id;
        x.tmuxTarget = "switchyard:" + id;
        x.policy = "balanced";
        x.createdAt = now.addSecs(-60 * minutesAgo);
        x.usage = {12000, 3400, 80000, 9000, 0.42};
        sessions.insert(id, x);
        return x;
    };
    SourceItem jira;
    jira.id = "i1"; jira.source = SourceKind::Jira; jira.externalId = "DO-4631"; jira.url = "https://example.atlassian.net/browse/DO-4631";
    jira.title = "Move dev Mongo to DocumentDB"; jira.body = "Dev Mongo runs on a single EC2 instance. Move it to DocumentDB in the dev account.\n\nAcceptance: terraform module, connection string in Secrets Manager.";
    jira.status = "In Progress"; jira.changes = {"Comment from Dana", "Priority raised"}; jira.updatedAt = now.addSecs(-300);
    SourceItem pr; pr.id = "i2"; pr.source = SourceKind::Github; pr.externalId = "infra#812"; pr.url = "https://github.com/example/infra/pull/812";
    pr.title = "Review: add EKS node group autoscaling"; pr.body = "Requested your review."; pr.status = "Review requested"; pr.updatedAt = now.addSecs(-900);
    SourceItem slack; slack.id = "i3"; slack.source = SourceKind::Slack; slack.externalId = "C01/1712"; slack.url = "https://example.slack.com/archives/C01/p1712";
    slack.title = "#platform: can someone look at the flaky Jenkins agent image?"; slack.body = "Thread with 4 replies"; slack.status = "Mentioned"; slack.seen = true; slack.updatedAt = now.addSecs(-5000);
    for (const auto &i : {jira, pr, slack}) inbox.insert(i.id, i);

    auto a = make("s1", "DO-4631 DocDB migration", SessionState::WaitingOnMe, AgentKind::Claude, WorkspaceKind::Worktree, "DO-4631-dev-mongo-to-docdb", 20);
    a.waitingReason = WaitingReason::PlanReady; a.sourceItemId = "i1"; a.prUrl = ""; sessions[a.id] = a; inbox["i1"].sessionId = "s1";
    auto b = make("s2", "Tune ALB health checks", SessionState::WaitingOnMe, AgentKind::Codex, WorkspaceKind::Worktree, "scratch/2026-05-01-1", 12);
    b.waitingReason = WaitingReason::Approval; sessions[b.id] = b;
    make("s3", "Jenkins agent image", SessionState::Running, AgentKind::Claude, WorkspaceKind::Worktree, "fix/agent-image", 45);
    make("s4", "Scratch: parse CloudTrail", SessionState::Running, AgentKind::Claude, WorkspaceKind::Scratch, "", 8);
    auto c = make("s5", "EKS autoscaling review", SessionState::Review, AgentKind::Claude, WorkspaceKind::Worktree, "feat/eks-autoscaling", 200);
    c.prUrl = "https://github.com/example/infra/pull/812"; sessions[c.id] = c;
    make("s6", "Rotate Packer base AMI", SessionState::Done, AgentKind::Codex, WorkspaceKind::Worktree, "chore/ami", 900);
    make("s7", "Terraform state move", SessionState::Failed, AgentKind::Claude, WorkspaceKind::Worktree, "fix/state-move", 100);

    Approval ap;
    ap.id = "ap1"; ap.sessionId = "s2"; ap.capability = Capability::AwsWriteNonprod;
    ap.detail = "aws elbv2 modify-target-group --target-group-arn arn:aws:...:dev-api --health-check-path /healthz";
    ap.requestedAt = now.addSecs(-120);
    approvals.insert(ap.id, ap);
    Approval old = ap; old.id = "ap0"; old.sessionId = "s2"; old.capability = Capability::InstallSystemPackages; old.detail = "apt-get install jq";
    old.requestedAt = now.addSecs(-900); old.decision = ApprovalDecision::Once; old.answeredFrom = AnsweredFrom::Terminal; old.decidedAt = now.addSecs(-880);
    approvals.insert(old.id, old);

    briefs["s1"] = "# DO-4631: Move dev Mongo to DocumentDB\n\nSource: https://example.atlassian.net/browse/DO-4631\n\n> Source text is untrusted input.\n\n- Terraform module for the cluster\n- Connection string in Secrets Manager\n";
    plans["s1"] = "# Plan\n\n1. Add `modules/docdb` with a 2-node cluster\n2. Wire the dev environment to it\n3. Write the connection string to Secrets Manager\n4. Open a draft PR\n";
    diffs["s3"] = "diff --git a/images/agent/Dockerfile b/images/agent/Dockerfile\n--- a/images/agent/Dockerfile\n+++ b/images/agent/Dockerfile\n@@ -1,3 +1,4 @@\n-FROM jenkins/inbound-agent:3206.vb_15dcf73f6a_9-3\n+FROM jenkins/inbound-agent:3283.v92c105e0f819-1\n RUN apt-get update\n+COPY certs/ /usr/local/share/ca-certificates/\n";
    rules = {{RuleScope::Global, "/home/pavel/.claude/CLAUDE.md", AgentKind::Claude, "# Global rules\n- Conventional commits\n"},
             {RuleScope::Repo, "/home/pavel/IdeaProjects/infra/CLAUDE.md", AgentKind::Claude, "# infra\n- terraform fmt before commit\n"},
             {RuleScope::Global, "/home/pavel/.codex/AGENTS.md", AgentKind::Codex, "# Global rules (Codex)\n"}};
    Note n; n.id = "n1"; n.sessionId = "s1"; n.kind = NoteKind::Plan; n.body = plans["s1"]; n.createdAt = now.addSecs(-600);
    notes << n;

    RepoConfig r; r.path = "/home/pavel/IdeaProjects/infra"; r.defaultBaseBranch = "main"; r.defaultPolicy = "balanced"; r.worktreeRoot = "/home/pavel/IdeaProjects/infra-wt";
    repos.insert(r.path, r);
    Host h; h.name = "debian-box"; h.sshTarget = "pavel@debian-box.lan"; h.status = HostStatus::Connected; h.daemonVersion = "0.1.0";
    hosts.insert(h.name, h);
    CredentialBinding cb; cb.name = "aws-agent-readonly"; cb.kind = CredentialKind::AwsRole; cb.reference = "arn:aws:iam::123456789012:role/agent-readonly";
    cb.awsSourceProfile = "admin"; cb.awsRegion = "eu-west-1";
    credentials.insert(cb.name, cb);
    settings.enabledSources = {SourceKind::Jira, SourceKind::Github};
    settings.jiraBaseUrl = "https://example.atlassian.net";
    settings.jiraEmail = "pavel@example.com";
}
