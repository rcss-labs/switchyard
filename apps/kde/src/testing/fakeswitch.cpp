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
    settings.onLimit = OnLimit{}; // a Core that switches engines has the setting
    switchOptions = {
        QJsonObject{{"agent", "claude"}, {"available", true}, {"has_tab", true}},
        QJsonObject{{"agent", "codex"}, {"available", true}},
        QJsonObject{{"agent", "opencode"}, {"available", false}, {"reason", "OpenCode is not installed on this computer"}},
    };
}

void FakeDaemon::finishSwitch(const QString &id)
{
    if (const auto waiting = sessions.value(id).switching) switchNow(id, waiting->to);
}

/// Core: the old engine becomes a paused entry, the new one works, and nothing is switching any more.
void FakeDaemon::switchNow(const QString &id, const AgentKind &to)
{
    Session s = sessions.value(id);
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
        // A switch that asks is answered by accept_gaps (docs/api.md); any other switch under way is busy.
        const bool answersAsks = s.switching && s.switching->phase == SwitchPhase::Asks && p.value("accept_gaps").toBool();
        // "now" for the engine a switch already waits for makes that switch at once.
        const bool hurries = s.switching && s.switching->phase == SwitchPhase::Finishing && p.value("when").toString() == "now"
                             && s.switching->to.word() == p.value("agent").toString();
        if (s.switching && !answersAsks && !hurries) return refusal("busy");
        const bool working = s.state == SessionState::Running || s.question || s.waitingReason == WaitingReason::Terminal;
        if (working && !p.contains("when")) return refusal("working");
        const AgentKind to(p.value("agent").toString());
        for (const auto &option : std::as_const(switchOptions)) {
            const QJsonObject o = option.toObject();
            if (o.value("agent").toString() == to.word() && !o.value("available").toBool()) return refusal("unavailable");
        }
        if (!switchGaps.isEmpty() && !p.value("accept_gaps").toBool()) return refusal("gaps", {{"gaps", switchGaps}});

        if (working && p.value("when").toString() == "finished") {
            Switching waiting;
            waiting.to = to;
            waiting.phase = SwitchPhase::Finishing;
            s.switching = waiting;
            pushSession(s);
        } else {
            switchNow(id, to);
        }
        return FakeReply::ok(sessions.value(id).toJson());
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
        // Core: the last 60 messages without `from`. A page that is too large for the link keeps its end.
        const QJsonArray all = view.value("messages").toArray();
        const int count = p.value("count").toInt(60);
        int from = p.contains("from") ? p.value("from").toInt() : qMax(0, int(all.size()) - count);
        const int to = qMin(int(all.size()), from + count);
        from = qMax(from, to - conversationLimit);
        QJsonArray page;
        for (int i = from; i < to; ++i) page << all.at(i);
        view.insert("from", from);
        view.insert("messages", page);
        view.insert("earlier", from > 0);
        view.insert("later", to < all.size());
        QString conversation;
        for (const EngineTab &tab : sessions.value(p.value("id").toString()).engines)
            if (tab.agent.word() == agent) conversation = tab.conversationId;
        view.insert("key", agent + ":" + (conversation.isEmpty() ? QStringLiteral("c1") : conversation));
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
