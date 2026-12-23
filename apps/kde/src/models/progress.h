// How far each agent is (docs/superpowers/specs/2026-12-23-progress-ready-teach-files-design.md, 24): the clock of the
// rows and the step list of the one agent that is shown. The rows themselves read AgentModel.
#pragma once

#include <QObject>
#include <QSet>
#include <QTimer>
#include <QVariantMap>
#include <functional>
#include <optional>

#include "client/wire.h"
#include "models/insightcontrollers.h" // RpcFunction

namespace sy {

class ProgressController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    /// Ticks twice a minute: for how long an agent works is counted from it.
    Q_PROPERTY(double now READ now NOTIFY ticked)
    /// {id, line, done, total, since, lists: [{worker, heading, steps: [{text, state}], folded, more}]} of the agent
    /// that is shown.
    Q_PROPERTY(QVariantMap card READ card NOTIFY cardChanged)
    /// "No agent keeps a step list": the setting is off and no running agent has one.
    Q_PROPERTY(bool offHint READ offHint NOTIFY changed)
public:
    struct World {
        std::function<std::optional<Session>(const QString &)> session;
        std::function<bool()> noList; ///< an agent runs and none of the running ones has a list
        std::function<bool()> switchedOff;
    };
    ProgressController(RpcFunction rpc, World world, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    double now() const;
    QVariantMap card() const;
    bool offHint() const;

    /// The list of this agent is on screen.
    Q_INVOKABLE void watch(const QString &id);
    Q_INVOKABLE void unwatch(const QString &id);
    /// "18 min", "1 h 5 min"; empty when nothing says since when.
    Q_INVOKABLE static QString elapsed(double since, double now);
    /// Shows the done steps of one list again.
    Q_INVOKABLE void unfold(const QString &worker);
    /// An agent reported; what is shown of it is read again.
    void took(const Session &session);
    /// The agents or the settings changed.
    void refresh() { emit changed(); }

signals:
    void changed();
    void cardChanged();
    void ticked();

private:
    void read();

    RpcFunction m_rpc;
    World m_world;
    bool m_supported = false;
    QString m_id;
    RunProgress m_read; ///< what the session said when the list was last asked for
    QJsonArray m_lists;
    QSet<QString> m_unfolded;
    int m_asked = 0, m_taken = 0;
    QTimer m_clock;
};

} // namespace sy
