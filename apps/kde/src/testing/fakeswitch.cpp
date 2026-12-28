// Switching the engine of an agent in the fake Core (docs/api.md "Switching the engine").
#include "fakedaemon.h"

#include <QJsonArray>

#include "client/wire.h"

using namespace sy;

namespace {
FakeReply missingAgent(const QString &id) { return FakeReply::error(error_code::NotFound, "agent " + id + " not found"); }

FakeReply refusal(const QString &why, const QJsonObject &more = {})
{
    FakeReply r = FakeReply::error(error_code::Conflict, "the switch is refused: " + why);
    QJsonObject data = more;
    data.insert("why", why);
    r.errorData = data;
    return r;
}
}

void FakeDaemon::seedSwitch()
{
    capabilities << "engine_switch";
    switchOptions = {
        QJsonObject{{"agent", "claude"}, {"available", true}, {"has_tab", true}},
        QJsonObject{{"agent", "codex"}, {"available", true}},
        QJsonObject{{"agent", "opencode"}, {"available", false}, {"reason", "OpenCode is not installed on this computer"}},
    };
}

void FakeDaemon::installSwitch()
{
    m_server.setHandler("sessions.switch_options", [this](const QJsonObject &p) {
        if (!sessions.contains(p.value("id").toString())) return missingAgent(p.value("id").toString());
        return FakeReply::ok(switchOptions);
    });
    m_server.setHandler("sessions.switch_engine", [this](const QJsonObject &p) {
        switches << p;
        const QString id = p.value("id").toString();
        if (!sessions.contains(id)) return missingAgent(id);
        Session s = sessions.value(id);
        const bool working = s.state == SessionState::Running || s.state == SessionState::WaitingOnMe;
        if (working && !p.contains("when")) return refusal("working");
        const AgentKind to(p.value("agent").toString());
        for (const auto &option : std::as_const(switchOptions)) {
            const QJsonObject o = option.toObject();
            if (o.value("agent").toString() == to.word() && !o.value("available").toBool()) return refusal("unavailable");
        }
        if (!switchGaps.isEmpty() && !p.value("accept_gaps").toBool()) return refusal("gaps", {{"gaps", switchGaps}});

        // Core: the old engine becomes a paused entry, the new one works, and nothing is switching any more.
        const AgentKind from = s.agent;
        const QDateTime now = QDateTime::currentDateTimeUtc();
        if (s.engines.isEmpty()) s.engines << EngineTab{from};
        for (EngineTab &tab : s.engines)
            if (tab.agent == from) tab.pausedAt = now;
        bool hasTabForNew = false;
        for (EngineTab &tab : s.engines) {
            if (tab.agent != to) continue;
            tab.pausedAt.reset();
            tab.limitResetsAt.reset();
            hasTabForNew = true;
        }
        if (!hasTabForNew) s.engines << EngineTab{to};
        s.agent = to;
        s.state = SessionState::Running;
        s.waitingReason.reset();
        s.question.reset();
        s.switching.reset();
        pushSession(s);
        return FakeReply::ok(s.toJson());
    });
    m_server.setHandler("sessions.switch_cancel", [this](const QJsonObject &p) {
        const QString id = p.value("id").toString();
        if (!sessions.contains(id)) return missingAgent(id);
        Session s = sessions.value(id);
        s.switching.reset();
        pushSession(s);
        return FakeReply::ok(s.toJson());
    });
    m_server.setHandler("sessions.conversation", [this](const QJsonObject &p) {
        conversationAsks << p;
        const QString agent = p.value("agent").toString();
        QJsonObject view = conversationPages.value(agent);
        view.insert("key", agent + ":" + p.value("id").toString());
        return FakeReply::ok(view);
    });
    m_server.setHandler("sessions.on_limit", [this](const QJsonObject &p) {
        onLimitAsks << p;
        const QString id = p.value("id").toString();
        if (!sessions.contains(id)) return missingAgent(id);
        Session s = sessions.value(id);
        s.onLimit = p.contains("on_limit") ? std::optional<OnLimit>(OnLimit::fromJson(p.value("on_limit").toObject())) : std::nullopt;
        pushSession(s);
        return FakeReply::ok(s.toJson());
    });
}
