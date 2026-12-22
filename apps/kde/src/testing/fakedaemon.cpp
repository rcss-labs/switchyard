#include "fakedaemon.h"

#include <QJsonArray>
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

void FakeDaemon::addApproval(const Approval &approval)
{
    approvals.insert(approval.id, approval);
    m_server.pushEvent({{"type", "approval_requested"}, {"data", approval.toJson()}});
    setState(approval.sessionId, SessionState::WaitingOnMe, WaitingReason::Approval);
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

void FakeDaemon::pushNotice(const QString &kind, const QString &title, const QString &body)
{
    m_server.pushEvent({{"type", "notice"}, {"data", QJsonObject{{"kind", kind}, {"title", title}, {"body", body}, {"session_id", QJsonValue()}}}});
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
        return withSession(p, [this](Session &x) { x.state = SessionState::Running; x.waitingReason.reset(); x.planApproved = true; pushSession(x); return sessionReply(x); });
    });
    s.setHandler("sessions.request_plan_changes", [this](const QJsonObject &p) {
        return withSession(p, [this](Session &x) { x.state = SessionState::Planning; x.waitingReason.reset(); pushSession(x); return sessionReply(x); });
    });
    s.setHandler("policies.known_gaps", [this](const QJsonObject &p) {
        if (!knownGapsMethod) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        return FakeReply::ok(QJsonArray::fromStringList(knownGapsByAgent.value(p.value("agent").toString())));
    });
    s.setHandler("sessions.retry", [this](const QJsonObject &p) {
        lastRetry = p;
        return withSession(p, [this, p](Session &x) {
            // Like Core: a repository with its own hooks does not start until the owner has decided.
            const bool trusted = p.value("trust_project_hooks").toBool(), isolated = p.value("isolate_project").toBool();
            // Files that cannot be reviewed can never be trusted, only isolated or discarded (docs/api.md, "Project consent").
            if (trusted && !x.unreviewableFiles.isEmpty())
                return FakeReply::error(error_code::Conflict, "the project's files cannot be reviewed: run without its settings or discard the agent");
            if (x.needsProjectConsent && !trusted && !isolated)
                return FakeReply::error(error_code::Conflict, "this repository has its own hooks: allow them or start without its settings");
            if (isolated) { x.outsidePolicy.clear(); x.unreviewableFiles.clear(); } // nothing from the project is loaded
            x.needsProjectConsent = false;
            x.failureReason.clear();
            x.state = SessionState::Running;
            pushSession(x);
            return sessionReply(x);
        });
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
        // Scratch agents, and any agent that never started (failed while preparing, or waiting for the owner's consent).
        const bool neverStarted = it->state == SessionState::Failed || it->needsProjectConsent;
        if (it->workspaceKind != WorkspaceKind::Scratch && !neverStarted)
            return FakeReply::error(error_code::Conflict, "only scratch agents, or agents that never started, can be discarded");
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
        return requireAdmin(p, [this, p] {
            const auto incoming = p.value("settings").toObject();
            for (const char *key : {"claude_path", "codex_path"}) {
                const QString path = incoming.value(key).toString();
                if (path.isEmpty() || path == settings.toJson().value(key).toString()) continue; // only a new value is checked
                if (!path.startsWith('/') && !path.startsWith("~/"))
                    return FakeReply::error(error_code::InvalidParams, QString("%1 must be a full path to an executable file, such as /usr/local/bin/%2").arg(key, QString(key).section('_', 0, 0)));
                if (brokenPrograms.contains(path))
                    return FakeReply::error(error_code::InvalidParams, QString("%1 is not an executable file").arg(path));
            }
            settings = Settings::fromJson(incoming);
            return FakeReply::ok(settings.toJson());
        });
    });
    s.setHandler("agents.programs", [this](const QJsonObject &) {
        if (!programsMethod) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        QJsonArray out;
        const QJsonObject current = settings.toJson();
        for (const QString agent : {"claude", "codex"}) {
            QString set = current.value(agent + "_path").toString();
            if (set.startsWith("~/")) set = "/home/pavel/" + set.mid(2);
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
                o["path"] = agent == "claude" ? "/home/pavel/.local/bin/claude" : "/usr/local/bin/codex";
                o["problem"] = QJsonValue();
            }
            out.append(o);
        }
        return FakeReply::ok(out);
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
        return requireAdmin(p, [this, p, findExt, changed] {
            auto *e = findExt(p.value("id").toString());
            if (!e) return FakeReply::error(error_code::NotFound, "no such skill or plugin");
            if (!e->value("can_toggle").toBool()) return FakeReply::error(error_code::Conflict, "this cannot be switched on or off");
            (*e)["enabled"] = p.value("enabled").toBool();
            changed();
            return FakeReply::ok(*e);
        });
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
        return requireAdmin(p, [this, p, changed] {
            const QString name = p.value("name").toString(), market = p.value("marketplace").toString(), agent = p.value("agent").toString();
            for (auto &a : availablePlugins) {
                if (a.value("name").toString() != name || a.value("marketplace").toString() != market || a.value("agent").toString() != agent) continue;
                if (a.value("installed").toBool()) return FakeReply::error(error_code::Conflict, "already installed");
                a["installed"] = true;
                QJsonObject e{{"id", agent + ":plugin:" + name}, {"kind", "plugin"}, {"agent", agent}, {"scope", "user"}, {"name", name},
                              {"description", a.value("description")}, {"version", a.value("version")}, {"source", market},
                              {"path", "/home/pavel/." + agent + "/plugins/" + name}, {"enabled", true}, {"can_toggle", true},
                              {"can_remove", true}, {"runs_code", a.value("runs_code").isArray() ? a.value("runs_code") : QJsonValue(QJsonArray())}};
                extensions.append(e);
                extensionMarkdown.insert(e.value("id").toString(), "# " + name + "\n\n" + a.value("description").toString());
                changed();
                return FakeReply::ok(e);
            }
            return FakeReply::error(error_code::NotFound, "no such plugin in that marketplace");
        });
    });
    s.setHandler("extensions.update", [this, findExt, changed](const QJsonObject &p) {
        return requireAdmin(p, [this, p, findExt, changed] {
            auto *e = findExt(p.value("id").toString());
            if (!e) return FakeReply::error(error_code::NotFound, "no such skill or plugin");
            (*e)["version"] = "9.9.9";
            changed();
            return FakeReply::ok(*e);
        });
    });
    s.setHandler("extensions.remove", [this, findExt, changed](const QJsonObject &p) {
        return requireAdmin(p, [this, p, findExt, changed] {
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
    });
    s.setHandler("marketplaces.list", [this](const QJsonObject &) { QJsonArray a; for (const auto &m : marketplaces) a.append(m); return FakeReply::ok(a); });
    s.setHandler("marketplaces.add", [this, changed](const QJsonObject &p) {
        return requireAdmin(p, [this, p, changed] {
            const QString source = p.value("source").toString();
            if (source.trimmed().isEmpty()) return FakeReply::error(error_code::InvalidParams, "source is empty");
            QJsonObject m{{"agent", p.value("agent")}, {"name", source.section('/', -1)}, {"source", source}};
            marketplaces.append(m);
            changed();
            return FakeReply::ok(m);
        });
    });
    s.setHandler("marketplaces.remove", [this, changed](const QJsonObject &p) {
        return requireAdmin(p, [this, p, changed] {
            const int before = marketplaces.size();
            marketplaces.removeIf([&](const QJsonObject &m) { return m.value("name") == p.value("name") && m.value("agent") == p.value("agent"); });
            if (marketplaces.size() == before) return FakeReply::error(error_code::NotFound, "no such marketplace");
            changed();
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
    sessions["s7"].failureReason = "git worktree add failed: fatal: 'fix/state-move' is already checked out at '/home/pavel/IdeaProjects/infra'. "
                                   "Remove the other worktree or pick another branch name, then retry.";

    Approval ap;
    ap.id = "ap1"; ap.sessionId = "s2"; ap.capability = Capability::AwsWriteNonprod;
    ap.detail = "aws elbv2 modify-target-group --target-group-arn arn:aws:...:dev-api --health-check-path /healthz";
    ap.requestedAt = now.addSecs(-120);
    ap.also = {{"network_outside_allowlist", "elasticloadbalancing.eu-west-1.amazonaws.com"}, {"aws_read", "aws elbv2 describe-target-groups"}};
    approvals.insert(ap.id, ap);
    Approval old = ap; old.also.clear(); old.id = "ap0"; old.sessionId = "s2"; old.capability = Capability::InstallSystemPackages; old.detail = "apt-get install jq";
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
    auto ext = [&](const QString &id, const QString &kind, const QString &agent, const QString &scope, const QString &name, const QString &desc,
                   const QString &version, const QString &source, bool enabled, bool toggle, bool remove, const QString &plugin, const QStringList &runs) {
        QJsonObject e{{"id", id}, {"kind", kind}, {"agent", agent}, {"scope", scope}, {"name", name}, {"description", desc},
                      {"path", "/home/pavel/." + agent + "/" + name}, {"enabled", enabled}, {"can_toggle", toggle}, {"can_remove", remove}};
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
