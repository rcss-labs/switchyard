#include "models/engineswitch.h"

#include <QJsonArray>

#include "models/agentkinds.h"

namespace sy {

namespace {
QVariantMap optionMap(const SwitchOption &option)
{
    QVariantMap m;
    m["agent"] = toWire(option.agent);
    m["name"] = agent_kinds::name(option.agent);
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
        if (!agent_kinds::find(engine.agent)) continue;
        const bool working = engine.agent == session.agent;
        QVariantMap tab;
        tab["agent"] = toWire(engine.agent);
        tab["name"] = agent_kinds::name(engine.agent);
        tab["working"] = working;
        tab["paused"] = !working && engine.pausedAt.has_value();
        tab["resetsAt"] = engine.limitResetsAt.value_or(QDateTime());
        out << tab;
    }
    return out;
}

void EngineSwitchController::options(const QString &id)
{
    if (!m_supported) return;
    m_rpc(QString::fromLatin1(method::SessionsSwitchOptions), {{"id", id}}, [this, id](const RpcResult &r) {
        if (!r.ok) {
            emit failed(r.errorMessage);
            return;
        }
        QVariantList out;
        for (const auto &value : r.result.toArray()) out << optionMap(SwitchOption::fromJson(value.toObject()));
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
        if (r.errorCode != error_code::Conflict) {
            emit failed(r.errorMessage);
            return;
        }
        const QJsonObject data = r.errorData.toObject();
        QStringList gaps;
        for (const auto &gap : data.value("gaps").toArray()) gaps << gap.toString();
        emit refused(id, data.value("why").toString(), gaps);
    });
}

void EngineSwitchController::cancel(const QString &id)
{
    if (!m_supported) return;
    m_rpc(QString::fromLatin1(method::SessionsSwitchCancel), {{"id", id}}, [this](const RpcResult &r) {
        if (!r.ok) emit failed(r.errorMessage);
    });
}

void EngineSwitchController::conversation(const QString &id, const QString &agent, int from)
{
    if (!m_supported) return;
    m_rpc(QString::fromLatin1(method::SessionsConversation), {{"id", id}, {"agent", agent}, {"from", from}},
          [this, id, agent](const RpcResult &r) {
              if (!r.ok) {
                  emit failed(r.errorMessage);
                  return;
              }
              emit conversationLoaded(id, agent, r.result.toObject().toVariantMap());
          });
}

void EngineSwitchController::setOnLimit(const QString &id, const std::optional<OnLimit> &limit)
{
    if (!m_supported) return;
    QJsonObject params{{"id", id}};
    if (limit) params.insert("on_limit", limit->toJson());
    m_rpc(QString::fromLatin1(method::SessionsOnLimit), params, [this](const RpcResult &r) {
        if (!r.ok) emit failed(r.errorMessage);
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
