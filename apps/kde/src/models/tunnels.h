// Tunnels (docs/api.md, "Tunnels"): a local port that reaches a port through a host. Read only while the card is on
// screen. It shows and asks; Core runs the ssh.
#pragma once

#include <QJsonObject>
#include <QVariantMap>

#include "models/plan.h" // PlanRows

namespace sy {

class QuestionsController;

class TunnelsController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    /// Open tunnels, then the earlier ones; a row has `earlier`.
    Q_PROPERTY(sy::PlanRows *rows READ rows CONSTANT)
    Q_PROPERTY(QStringList notes READ notes NOTIFY changed)
    Q_PROPERTY(QString problem READ problem NOTIFY changed)
    /// What the last "Copy address" or "Tell an agent" did.
    Q_PROPERTY(QString said READ said NOTIFY changed)
public:
    TunnelsController(RpcFunction rpc, QuestionsController *terminals, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    Q_INVOKABLE void setShown(bool shown);
    void tunnelsChanged() { read(); }
    PlanRows *rows() { return &m_rows; }
    QStringList notes() const;
    QString problem() const { return m_problem; }
    QString said() const { return m_said; }

    /// `target` empty is 127.0.0.1 there; `local` 0 lets Core pick. False, with the reason in `problem`, when a port is none.
    Q_INVOKABLE bool openTunnel(const QString &host, const QString &target, const QString &port, const QString &local, const QString &name);
    Q_INVOKABLE void reopen(const QString &id);
    /// "Open here" on a server of a host: a tunnel to it, and the browser once it is open.
    Q_INVOKABLE void openHere(const QString &host, const QString &target, int port);
    Q_INVOKABLE void close(const QString &id);
    Q_INVOKABLE void forget(const QString &id);
    Q_INVOKABLE void openWeb(const QString &id);
    Q_INVOKABLE void copy(const QString &id);
    /// Puts "NAME is reachable at 127.0.0.1:PORT." into the agent's message field, without Return.
    Q_INVOKABLE void tell(const QString &id, const QString &session);

signals:
    void opened(); ///< Core took what openTunnel asked for
    void changed();
    void linkRequested(const QString &url);
    void copyRequested(const QString &text);

private:
    void read();
    void send(const QString &method, const QJsonObject &params, bool form = false);
    void take(const QJsonObject &answer);
    QJsonObject byId(const QString &id) const;
    void say(const QString &what);
    void settle();
    QString idOf(const QString &host, const QString &target, int port) const;

    RpcFunction m_rpc;
    QuestionsController *m_terminals;
    bool m_supported = false, m_shown = false;
    int m_asked = 0, m_taken = 0;
    QJsonObject m_answer;
    QString m_problem, m_said;
    PlanRows m_rows;
    int m_visit = 0;                          ///< counts how often the card was left
    QString m_wantHost, m_wantTarget;         ///< the server whose browser page is waited for
    int m_wantPort = 0;
};

} // namespace sy
