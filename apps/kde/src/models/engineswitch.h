// The switch of the engine of an agent (docs/api.md "Switching the engine"): the tabs of its engines, the switch itself, and
// the order of the engines at a limit. Nothing here changes an agent by itself: each call is asked of Core, which refuses
// what it must refuse.
#pragma once

#include <QObject>
#include <QVariantList>
#include <QVariantMap>
#include <optional>

#include "client/wire.h"
#include "models/insightcontrollers.h" // RpcFunction

namespace sy {

class EngineSwitchController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
public:
    explicit EngineSwitchController(RpcFunction rpc, QObject *parent = nullptr);

    /// Core has the capability "engine_switch"; without it nothing is asked.
    bool supported() const { return m_supported; }
    void setSupported(bool on);

    /// One tab per engine of the agent, in order of first use: {agent, name, working, paused, resetsAt}. An agent with one
    /// engine has one tab, for the working engine. An engine this app does not know has no tab.
    QVariantList tabs(const Session &session) const;
    /// sessions.switch_options: `optionsLoaded` with one {agent, name, available, reason, warning, hasTab, limitReached, resetsAt}
    /// for each engine.
    void options(const QString &id);
    /// sessions.switch_engine. `when` is "finished" or "now", or empty for an agent that is not working. A refusal is
    /// `refused` with Core's `why` and, for "gaps", the conversations that could not be read.
    void switchTo(const QString &id, const QString &agent, const QString &remark, const QString &when, bool acceptGaps);
    /// sessions.switch_cancel: ends a switch that waits.
    void cancel(const QString &id);
    /// sessions.conversation: `conversationLoaded` with the page of one engine's conversation as Core sent it.
    void conversation(const QString &id, const QString &agent, int from);
    /// sessions.on_limit. Without a value the agent goes back to the setting.
    void setOnLimit(const QString &id, const std::optional<OnLimit> &limit);
    /// The order with the engine at `index` moved by `by` places. A move past either end changes nothing; no engine is lost.
    static QList<EngineChoice> move(QList<EngineChoice> order, int index, int by);

signals:
    void changed();
    void optionsLoaded(const QString &id, const QVariantList &options);
    void conversationLoaded(const QString &id, const QString &agent, const QVariantMap &view);
    void refused(const QString &id, const QString &why, const QStringList &gaps);
    void failed(const QString &message);

private:
    RpcFunction m_rpc;
    bool m_supported = false;
};

} // namespace sy
