// The limits of the plans (docs/superpowers/specs/2026-12-23-circles-collisions-limits-design.md, 40): what the tools
// told, two switches, and the line Core asks to have typed after a reset. Nothing here limits an agent.
#pragma once

#include <QHash>
#include <QJsonObject>
#include <QObject>
#include <QSet>
#include <QTimer>
#include <QVariantMap>
#include <functional>
#include <optional>

#include "client/wire.h"
#include "models/insightcontrollers.h" // RpcFunction

namespace sy {

class QuestionsController;

class LimitsController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(int revision READ revision NOTIFY changed)
    Q_PROPERTY(double now READ now NOTIFY changed)
    Q_PROPERTY(QString problem READ problem NOTIFY changed)
public:
    struct Sources {
        std::function<std::optional<Session>(const QString &)> session;
        std::function<QJsonObject()> settings; ///< as Core sent them
        std::function<void(const QJsonObject &)> settingsRead;
        std::function<QString()> clientId;
    };
    LimitsController(RpcFunction rpc, Sources sources, QuestionsController *terminals, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    int revision() const { return m_revision; }
    double now() const;
    QString problem() const { return m_problem; }

    /// limits_changed.
    void took(const QJsonObject &limits);
    void sessionChanged(const Session &session);
    void settingsChanged();

    /// {name, problem, credits, continues, notTold, windows: [{label, percent (-1: no bar), line, age}]}
    Q_INVOKABLE QVariantList tools(double now) const;
    Q_INVOKABLE QString summary(double now) const;
    Q_INVOKABLE QString waitingLine(double now) const;
    /// "claude" or "codex": the tool with more left, when the owner asked for that suggestion; otherwise empty.
    Q_INVOKABLE QString suggested() const;
    Q_INVOKABLE QString toolName(const QString &agent) const;
    /// A time as the app writes it short: "18:40", with the day when it is not today.
    Q_INVOKABLE QString clock(const QDateTime &at, double now) const;
    /// The options of sessions.switch_options with those at their limit last; a reset that has passed counts as free.
    Q_INVOKABLE QVariantList offerOrder(const QVariantList &options, double now) const;
    /// What stands beside an engine at its limit: "New at {time}", or "At its limit" without a time; empty for a free one.
    Q_INVOKABLE QString limitWords(const QVariantMap &option, double now) const;
    /// What the page of a stopped agent says; empty for one that is not stopped.
    Q_INVOKABLE QString stopLine(const QString &session, double now) const;
    Q_INVOKABLE bool switchOn(const QString &key) const;
    Q_INVOKABLE void setSwitch(const QString &key, bool on);
    /// terminal_type.
    void typeRequested(const QJsonObject &data);

signals:
    void changed();

private:
    void bump();
    void answer(const QString &typeId, const QString &refused);

    RpcFunction m_rpc;
    Sources m_sources;
    QuestionsController *m_terminals;
    bool m_supported = false;
    int m_revision = 0, m_asked = 0, m_taken = 0;
    QJsonObject m_limits;
    QString m_problem;
    QHash<QString, QPair<int, bool>> m_pending; ///< switches on their way, by key
    int m_saves = 0;
    QSet<QString> m_stopped, m_typedIds;
    QTimer m_clock;
};

} // namespace sy
