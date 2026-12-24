// An agent that seems to go in circles (docs/superpowers/specs/2026-12-23-circles-collisions-limits-design.md, 25).
// It tells the owner; nothing here stops or changes an agent.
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

class CirclesController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(int revision READ revision NOTIFY changed) // for bar() and quiet()
    Q_PROPERTY(double now READ now NOTIFY changed)
    /// {at, command, error, changed} of the agent whose tries are shown, the newest last.
    Q_PROPERTY(QVariantList tries READ tries NOTIFY triesChanged)
    Q_PROPERTY(QString triesProblem READ triesProblem NOTIFY triesChanged)
public:
    using SessionLookup = std::function<std::optional<Session>(const QString &)>;
    CirclesController(RpcFunction rpc, SessionLookup session, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    int revision() const { return m_revision; }
    double now() const;

    /// {headline, sentence, sample, kind}; empty when there is nothing to say about this agent.
    Q_INVOKABLE QVariantMap bar(const QString &id, double now) const;
    /// "It is fine" was said: the menu offers to watch again.
    Q_INVOKABLE bool quiet(const QString &id) const;
    Q_INVOKABLE void setQuiet(const QString &id, bool quiet);

    QVariantList tries() const { return m_tries; }
    QString triesProblem() const { return m_problem; }
    Q_INVOKABLE void watchTries(const QString &id);
    Q_INVOKABLE void unwatchTries();
    /// An agent reported.
    void took(const Session &session);
    void removed(const QString &id);

signals:
    /// A choice of the owner that Core could not keep.
    void failed(const QString &message);
    void changed();
    void triesChanged();
    /// The sign of this agent is over.
    void ended(const QString &id);

private:
    void read();

    RpcFunction m_rpc;
    SessionLookup m_session;
    bool m_supported = false;
    int m_revision = 0;
    QSet<QString> m_circling;
    QString m_watched, m_problem;
    std::optional<Circles> m_read; ///< what the session said when the tries were last asked for
    QVariantList m_tries;
    int m_asked = 0, m_taken = 0;
    QTimer m_clock;
};

} // namespace sy
