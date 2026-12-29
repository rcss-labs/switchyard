// The switch of the engine of an agent (docs/api.md "Switching the engine"): the tabs of its engines, the switch itself, and
// the order of the engines at a limit. Nothing here changes an agent by itself: each call is asked of Core, which refuses
// what it must refuse.
#pragma once

#include <QHash>
#include <QJsonValue>
#include <QObject>
#include <QVariantList>
#include <QVariantMap>
#include <optional>

#include "client/wire.h"
#include "models/insightcontrollers.h" // RpcFunction
#include "models/search.h"             // MessagesModel

namespace sy {

class EngineSwitchController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    /// The conversation of the paused tab that is read: its messages, whether older ones exist, and why it was not read.
    Q_PROPERTY(sy::MessagesModel *messages READ messages CONSTANT)
    Q_PROPERTY(bool earlier READ earlier NOTIFY readChanged)
    Q_PROPERTY(QString readProblem READ readProblem NOTIFY readChanged)
    /// The conversation that was chosen is on its way.
    Q_PROPERTY(bool loading READ loading NOTIFY readChanged)
public:
    explicit EngineSwitchController(RpcFunction rpc, QObject *parent = nullptr);

    /// Core has the capability "engine_switch"; without it nothing is asked.
    bool supported() const { return m_supported; }
    void setSupported(bool on);

    /// One tab per engine of the agent, in order of first use: {agent, name, working, paused, resetsAt}. An agent with one
    /// engine has one tab, for the working engine. Another engine than the working one that this app does not know has no tab.
    QVariantList tabs(const Session &session) const;
    /// sessions.switch_options: `optionsLoaded` with one {agent, name, available, reason, warning, hasTab, limitReached, resetsAt}
    /// for each engine.
    Q_INVOKABLE void options(const QString &id);
    /// sessions.switch_engine. `when` is "finished" or "now", or empty for an agent that is not working. A refusal is
    /// `refused` with Core's `why` and, for "gaps", the conversations that could not be read.
    /// `ticket` comes back with the answer, so that whoever asked knows the answer is to this asking.
    Q_INVOKABLE void switchTo(const QString &id, const QString &agent, const QString &remark, const QString &when, bool acceptGaps, int ticket = 0);
    /// sessions.switch_cancel: ends a switch that waits.
    Q_INVOKABLE void cancel(const QString &id);
    /// sessions.conversation: `conversationLoaded` with the page of one engine's conversation as Core sent it. Without
    /// `from` (below 0) the last page.
    Q_INVOKABLE void conversation(const QString &id, const QString &agent, int from = -1);
    MessagesModel *messages() { return &m_messages; }
    bool earlier() const { return m_earlier; }
    QString readProblem() const { return m_readProblem; }
    bool loading() const { return m_loading; }
    /// Reads the last page of one engine's conversation into `messages`, and `readEarlier` the page above it.
    Q_INVOKABLE void read(const QString &id, const QString &agent);
    Q_INVOKABLE void readEarlier();
    /// Asks again for the page that did not come.
    Q_INVOKABLE void readAgain();
    /// sessions.on_limit: {on, order: [{agent, use}]}. Without a value the agent goes back to the setting. One call at a
    /// time for each agent; the newest value is the one sent next, whatever is shown meanwhile.
    Q_INVOKABLE void setOnLimit(const QString &id, const QVariantMap &limit = {});
    /// {value}: the newest choice of the agent that is not answered, an empty value for the setting. Empty while none is.
    Q_INVOKABLE QVariantMap pendingLimit(const QString &id) const;
    /// Why the last choice of the agent was not stored; empty when it was.
    Q_INVOKABLE QString limitProblem(const QString &id) const { return m_limits.value(id).problem; }
    /// The order with the engine at `index` moved by `by` places. A move past either end changes nothing; no engine is lost.
    static QList<EngineChoice> move(QList<EngineChoice> order, int index, int by);

signals:
    void changed();
    /// `pendingLimit` or `limitProblem` of an agent is another.
    void limitChanged();
    /// The session as Core answered a choice with it.
    void answered(const QJsonObject &session);
    void optionsLoaded(const QString &id, const QVariantList &options);
    void conversationLoaded(const QString &id, const QString &agent, const QVariantMap &view);
    void readChanged();
    /// The last page is in `messages`.
    void readLoaded();
    /// Core took the switch: it is made, or it waits and `Session.switching` says for what.
    void switched(const QString &id, int ticket);
    void refused(const QString &id, const QString &why, const QStringList &gaps, const QString &message, int ticket);
    /// `call` is the method that failed.
    void failed(const QString &id, const QString &call, const QString &message, int ticket = 0);

private:
    void page(int from);
    void sendLimit(const QString &id);
    struct Limit {
        std::optional<QVariantMap> pending; ///< an empty map: back to the setting
        int count = 0; ///< of the choices made: tells whether the one that was sent is still the newest
        bool sending = false;
        QString problem;
    };

    RpcFunction m_rpc;
    QHash<QString, Limit> m_limits;
    bool m_supported = false;
    MessagesModel m_messages;
    QString m_readId, m_readAgent, m_readProblem;
    int m_reading = 0; ///< counts the conversations asked for: a late page of another one is dropped
    bool m_earlier = false, m_paging = false, m_loading = false;
    std::optional<int> m_failedFrom; ///< the page that did not come; below 0 the last one
};

} // namespace sy
