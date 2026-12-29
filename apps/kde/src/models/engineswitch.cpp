#include "models/engineswitch.h"

#include <QJsonArray>

#include "models/agentkinds.h"

namespace sy {

namespace {
/// As Core pages a conversation.
constexpr int kPage = 60;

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
    if (on) readAgain(); // Core is back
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

void EngineSwitchController::switchTo(const QString &id, const QString &agent, const QString &remark, const QString &when, bool acceptGaps, int ticket)
{
    if (!m_supported) return;
    QJsonObject params{{"id", id}, {"agent", agent}};
    if (!remark.isEmpty()) params.insert("remark", remark);
    if (!when.isEmpty()) params.insert("when", when);
    if (acceptGaps) params.insert("accept_gaps", true);
    m_rpc(QString::fromLatin1(method::SessionsSwitchEngine), params, [this, id, ticket](const RpcResult &r) {
        if (r.ok) {
            emit switched(id, ticket); // the session itself comes back as session_changed
            return;
        }
        const QJsonObject data = r.errorData.toObject();
        const QString why = data.value("why").toString();
        if (r.errorCode != error_code::Conflict || why.isEmpty()) {
            emit failed(id, QString::fromLatin1(method::SessionsSwitchEngine), r.errorMessage, ticket);
            return;
        }
        QStringList gaps;
        for (const auto &gap : data.value("gaps").toArray()) gaps << gap.toString();
        emit refused(id, why, gaps, r.errorMessage, ticket);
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

void EngineSwitchController::read(const QString &id, const QString &agent)
{
    if (!m_supported) return;
    m_readId = id;
    m_readAgent = agent;
    ++m_reading;
    m_paging = false;
    m_earlier = false;
    m_loading = true;
    m_failedFrom.reset();
    m_readProblem.clear();
    m_messages.reset({});
    emit readChanged();
    page(-1);
}

void EngineSwitchController::readEarlier()
{
    if (!m_earlier || m_paging) return;
    page(qMax(0, m_messages.firstNumber() - kPage));
}

void EngineSwitchController::readAgain()
{
    if (!m_failedFrom || m_paging) return;
    if (*m_failedFrom < 0) read(m_readId, m_readAgent);
    else page(*m_failedFrom);
}

void EngineSwitchController::page(int from)
{
    m_paging = true;
    m_failedFrom.reset();
    m_readProblem.clear();
    emit readChanged();
    const int first = m_messages.firstNumber();
    QJsonObject params{{"id", m_readId}, {"agent", m_readAgent}};
    if (from >= 0) {
        // Only up to what is there: an answer that is too large keeps its end, and more would be wasted.
        params.insert("from", from);
        params.insert("count", first - from);
    }
    m_rpc(QString::fromLatin1(method::SessionsConversation), params, [this, from, first, asked = m_reading](const RpcResult &r) {
        if (asked != m_reading) return;
        m_paging = m_loading = false;
        if (!r.ok) {
            m_failedFrom = from;
            m_readProblem = r.errorMessage;
            emit readChanged();
            return;
        }
        const QJsonObject view = r.result.toObject();
        QList<QJsonObject> rows;
        for (const auto &value : view.value("messages").toArray())
            if (from < 0 || value.toObject().value("n").toInt() < first) rows << value.toObject();
        m_earlier = view.value("earlier").toBool();
        if (from < 0) m_messages.reset(rows);
        else m_messages.prepend(rows);
        emit readChanged();
        if (from < 0) emit readLoaded();
    });
}

void EngineSwitchController::setOnLimit(const QString &id, const QVariantMap &limit)
{
    if (!m_supported) return;
    Limit &choice = m_limits[id];
    choice.pending = limit;
    ++choice.count;
    choice.problem.clear();
    emit limitChanged();
    sendLimit(id);
}

QVariantMap EngineSwitchController::pendingLimit(const QString &id) const
{
    const Limit choice = m_limits.value(id);
    if (!choice.pending) return {};
    return {{"value", choice.pending->isEmpty() ? QVariant::fromValue(nullptr) : QVariant(*choice.pending)}};
}

void EngineSwitchController::sendLimit(const QString &id)
{
    Limit &choice = m_limits[id];
    if (choice.sending || !choice.pending) return;
    choice.sending = true;
    QJsonObject params{{"id", id}};
    if (!choice.pending->isEmpty()) params.insert("on_limit", QJsonObject::fromVariantMap(*choice.pending));
    m_rpc(QString::fromLatin1(method::SessionsOnLimit), params, [this, id, sent = choice.count](const RpcResult &r) {
        Limit &choice = m_limits[id];
        choice.sending = false;
        if (r.ok) emit answered(r.result.toObject()); // before the choice is dropped: the rows never show the old value
        // Of a choice that a newer one has replaced, neither the value nor the failure counts.
        if (choice.count == sent) {
            choice.pending.reset();
            if (!r.ok) {
                choice.problem = r.errorMessage;
                emit failed(id, QString::fromLatin1(method::SessionsOnLimit), r.errorMessage);
            }
        }
        emit limitChanged();
        sendLimit(id);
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
