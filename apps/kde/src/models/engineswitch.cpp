#include "models/engineswitch.h"

#include <QJsonArray>

#include "models/agentkinds.h"

namespace sy {

namespace {
/// The engines there are, whatever agents.kinds says.
bool known(const AgentKind &agent) { return agent == AgentKind::Claude || agent == AgentKind::Codex || agent == AgentKind::Opencode; }

QString engineName(const AgentKind &agent)
{
    if (agent == AgentKind::Opencode && !agent_kinds::find(agent)) return QStringLiteral("OpenCode");
    return agent_kinds::name(agent);
}

QVariantMap optionMap(const SwitchOption &option)
{
    QVariantMap m;
    m["agent"] = toWire(option.agent);
    m["name"] = engineName(option.agent);
    m["available"] = option.available;
    m["reason"] = option.reason;
    m["warning"] = option.warning;
    m["hasTab"] = option.hasTab;
    m["limitReached"] = option.limitReached;
    m["resetsAt"] = option.resetsAt.value_or(QDateTime());
    return m;
}
}

EngineSwitchController::EngineSwitchController(RpcFunction rpc, QObject *parent) : QObject(parent), m_rpc(std::move(rpc)) {}

void EngineSwitchController::setSupported(bool on)
{
    m_supported = on;
    emit changed();
}

QVariantList EngineSwitchController::tabs(const Session &session) const
{
    QList<EngineTab> engines = session.engines;
    if (engines.isEmpty()) engines << EngineTab{session.agent};
    QVariantList out;
    for (const EngineTab &engine : engines) {
        const bool working = engine.agent == session.agent;
        if (!working && !known(engine.agent)) continue;
        // The working engine's own limit is the session's; its entry says nothing of it.
        const QDateTime resets = !working ? engine.limitResetsAt.value_or(QDateTime())
                                          : session.limitStop ? session.limitStop->resetsAt : QDateTime();
        QVariantMap tab;
        tab["agent"] = toWire(engine.agent);
        tab["name"] = engineName(engine.agent);
        tab["working"] = working;
        tab["paused"] = !working;
        tab["resetsAt"] = resets;
        out << tab;
    }
    return out;
}

void EngineSwitchController::options(const QString &id)
{
    if (!m_supported) return;
    m_rpc(QString::fromLatin1(method::SessionsSwitchOptions), {{"id", id}}, [this, id](const RpcResult &r) {
        if (!r.ok) {
            emit failed(id, QString::fromLatin1(method::SessionsSwitchOptions), r.errorMessage);
            return;
        }
        QVariantList out;
        for (const auto &value : r.result.toArray())
            if (const SwitchOption option = SwitchOption::fromJson(value.toObject()); known(option.agent)) out << optionMap(option);
        emit optionsLoaded(id, out);
    });
}

void EngineSwitchController::switchTo(const QString &id, const QString &agent, const QString &remark, const QString &when, bool acceptGaps)
{
    if (!m_supported) return;
    QJsonObject params{{"id", id}, {"agent", agent}};
    if (!remark.isEmpty()) params.insert("remark", remark);
    if (!when.isEmpty()) params.insert("when", when);
    if (acceptGaps) params.insert("accept_gaps", true);
    m_rpc(QString::fromLatin1(method::SessionsSwitchEngine), params, [this, id](const RpcResult &r) {
        if (r.ok) return; // the session comes back as session_changed
        const QJsonObject data = r.errorData.toObject();
        const QString why = data.value("why").toString();
        if (r.errorCode != error_code::Conflict || why.isEmpty()) {
            emit failed(id, QString::fromLatin1(method::SessionsSwitchEngine), r.errorMessage);
            return;
        }
        QStringList gaps;
        for (const auto &gap : data.value("gaps").toArray()) gaps << gap.toString();
        emit refused(id, why, gaps, r.errorMessage);
    });
}

void EngineSwitchController::cancel(const QString &id)
{
    if (!m_supported) return;
    m_rpc(QString::fromLatin1(method::SessionsSwitchCancel), {{"id", id}}, [this, id](const RpcResult &r) {
        if (!r.ok) emit failed(id, QString::fromLatin1(method::SessionsSwitchCancel), r.errorMessage);
    });
}

void EngineSwitchController::conversation(const QString &id, const QString &agent, int from)
{
    if (!m_supported) return;
    QJsonObject params{{"id", id}, {"agent", agent}};
    if (from >= 0) params.insert("from", from);
    m_rpc(QString::fromLatin1(method::SessionsConversation), params,
          [this, id, agent](const RpcResult &r) {
              if (!r.ok) {
                  emit failed(id, QString::fromLatin1(method::SessionsConversation), r.errorMessage);
                  return;
              }
              emit conversationLoaded(id, agent, r.result.toObject().toVariantMap());
          });
}

void EngineSwitchController::setOnLimit(const QString &id, const QVariantMap &limit)
{
    if (!m_supported) return;
    QJsonObject params{{"id", id}};
    if (!limit.isEmpty()) params.insert("on_limit", QJsonObject::fromVariantMap(limit));
    m_rpc(QString::fromLatin1(method::SessionsOnLimit), params, [this, id](const RpcResult &r) {
        if (!r.ok) emit failed(id, QString::fromLatin1(method::SessionsOnLimit), r.errorMessage);
    });
}

QList<EngineChoice> EngineSwitchController::move(QList<EngineChoice> order, int index, int by)
{
    const int target = index + by;
    if (index < 0 || index >= order.size() || target < 0 || target >= order.size()) return order;
    order.move(index, target);
    return order;
}

} // namespace sy
